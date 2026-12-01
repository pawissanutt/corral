use std::fs::{OpenOptions, TryLockError};

use anyhow::{Context, Result, ensure};
use serde_json::json;

use super::{DispatchAcp, LaunchRequest, PendingLaunch};
#[cfg(unix)]
use crate::runner::acp::{self, InitialReceipt};
use crate::{
    Actor, Blocked, Engine, Role, Run, SessionRef, Status, Store, config::HarnessKind,
    events::EventKind, prompt::PromptReferences, refuse, store::acp_initial::Initial,
    tasks::set_lifecycle,
};

pub(crate) mod candidate;

const INITIAL_UNKNOWN: &str = "ACP initial prompt delivery unknown";
const INITIAL_REJECTED: &str = "ACP initial prompt was rejected";

#[derive(Debug)]
pub(super) struct WorkerOptions<'a> {
    mode: Option<&'a str>,
    attended: bool,
}

impl Engine {
    pub(super) fn acp_worker_options<'a>(
        &'a self,
        profile: &str,
        actor: Actor,
        request: DispatchAcp<'a>,
    ) -> Result<Option<WorkerOptions<'a>>> {
        let definition = self
            .config
            .profiles
            .get(profile)
            .context("unknown profile")?;
        let harness = self.config.harnesses.get(&definition.harness);
        if harness.is_none_or(|h| h.kind(&definition.harness) != HarnessKind::Acp) {
            if request.mode.is_some() {
                return Err(refuse("--acp-mode requires an ACP worker profile", vec![]));
            }
            definition.reject_acp_launch(harness)?;
            return Ok(None);
        }
        if !request.enabled {
            return Err(refuse(
                "ACP worker dispatch requires an upgraded client",
                vec![],
            ));
        }
        if !matches!(actor, Actor::Owner | Actor::Auto) {
            return Err(refuse(
                "only the owner or scheduler may dispatch an ACP worker",
                vec![],
            ));
        }
        let mode = request.mode.or(definition.acp_mode.as_deref());
        if mode
            .is_some_and(|mode| mode.trim().is_empty() || mode.contains('\0') || mode.len() > 4096)
        {
            return Err(refuse(
                "ACP mode must be a nonblank ID of at most 4 KiB without NUL",
                vec![],
            ));
        }
        Ok(Some(WorkerOptions {
            mode,
            attended: actor == Actor::Owner,
        }))
    }

    pub(super) fn start_acp_worker(
        &self,
        store: &Store,
        pending: &mut PendingLaunch,
        run: &mut Run,
        request: &LaunchRequest<'_>,
        references: &PromptReferences,
        options: WorkerOptions<'_>,
    ) -> Result<()> {
        #[cfg(unix)]
        {
            ensure!(run.role == Role::Worker, "ACP only supports bound workers");
            let dir = pending
                .dir
                .as_deref()
                .context("ACP worker has no run directory")?;
            let initial = crate::prompt::worker_acp_prompt(
                &dir.join("prompt.md"),
                &crate::binary_path()?,
                request.task,
                run,
                request.note,
                &self.config,
                references,
            )?;
            acp::validate_worker_input(&initial)?;
            let worker = acp::start_worker(
                &self.config,
                acp::AcpWorkerLaunch {
                    workspace: &self.root,
                    run,
                    dir,
                    socket_root: None,
                    project: request.project,
                    acp_mode: options.mode,
                    attended: options.attended,
                    initial: &initial,
                },
            )?;
            run.session = Some(worker.session().clone());
            pending.worker = Some(worker);
            store.insert_run(run)?;
            store.stage_acp_initial(run, &initial)?;
            pending.initial = Some(run.clone());
            Ok(())
        }
        #[cfg(not(unix))]
        {
            let _ = (
                store,
                pending,
                run,
                request,
                references,
                options.mode,
                options.attended,
            );
            Err(refuse("ACP worker launch requires Unix sockets", vec![]))
        }
    }

    /// Gate daemon and engine owner input on the receipt committed by the same
    /// run. The sender must independently verify the live endpoint.
    pub fn require_acp_worker_input_ready(&self, run: &Run) -> Result<()> {
        let current = self.store.latest_run(&run.task, Role::Worker)?;
        if run.role == Role::Worker
            && matches!(run.session, Some(SessionRef::Acp { .. }))
            && current.is_some_and(|current| {
                current.ended.is_none() && current.id == run.id && current.session == run.session
            })
            && self.store.acp_initial(run)? == Some(Initial::Delivered)
        {
            return Ok(());
        }
        Err(refuse(
            "ACP input requires the live committed worker and a confirmed initial prompt receipt",
            vec![],
        ))
    }

    /// After a successful commit, or on sync after a crash, claim definitely
    /// unsent input once. A claimed input is never resent, even when the host
    /// does not know it; only independently verified positive evidence settles it.
    #[cfg(unix)]
    pub(crate) fn recover_acp_initial(&self, run: &Run) -> Result<()> {
        self.recover_initial_with(
            run,
            |run, text| {
                let identity = candidate::require_identity(&self.store, run)
                    .and_then(|()| crate::checkout::Checkout::from_run(run)?.verify_branch());
                if identity.is_err() {
                    // The record still belongs to this committed run, but
                    // its checkout changed before the attempt. Do not send.
                    return Err(acp::InitialRejected.into());
                }
                acp::send_initial(run, text).map(|_| ())
            },
            acp::observe_initial,
        )
    }

    #[cfg(not(unix))]
    pub(crate) fn recover_acp_initial(&self, _: &Run) -> Result<()> {
        Ok(())
    }

    #[cfg(unix)]
    fn recover_initial_with(
        &self,
        run: &Run,
        send: impl FnOnce(&Run, &str) -> Result<()>,
        observe: impl Fn(&Run) -> Result<Option<InitialReceipt>>,
    ) -> Result<()> {
        if !matches!(run.session, Some(SessionRef::Acp { .. }))
            || !matches!(
                self.store.acp_initial(run)?,
                Some(Initial::Pending | Initial::Claimed | Initial::Unknown)
            )
        {
            return Ok(());
        }
        // Reconciliation must not confuse a slow first send with an abandoned
        // claim. This is not the checkout lease; an agent may explicitly submit.
        let lease = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(
                self.state_dir
                    .join("locks")
                    .join(format!("acp-initial-{}-{}", run.task, run.id)),
            )
            .context("open ACP initial delivery lease")?;
        match lease.try_lock() {
            Ok(()) => (),
            Err(TryLockError::WouldBlock) => return Ok(()),
            Err(TryLockError::Error(error)) => {
                return Err(error).context("lock ACP initial delivery");
            }
        }
        let (state, text) = self.store.transaction(|store| {
            if !Self::current_acp_initial_run(store, run)? {
                return Ok((None, None));
            }
            let state = store.acp_initial(run)?;
            let text = if state == Some(Initial::Pending)
                && store.require_task(&run.task)?.status == Status::Running
            {
                store.claim_acp_initial(run)?
            } else {
                None
            };
            Ok((state, text))
        })?;
        let observed_receipt = || match observe(run) {
            Ok(Some(InitialReceipt::Delivered)) => Initial::Delivered,
            Ok(Some(InitialReceipt::Rejected)) => Initial::Rejected,
            _ => Initial::Unknown,
        };
        let receipt = match (state, text) {
            (Some(Initial::Pending), Some(text)) => match send(run, &text) {
                Ok(()) => Initial::Delivered,
                Err(error) if error.is::<acp::InitialRejected>() => Initial::Rejected,
                Err(_) => observed_receipt(),
            },
            (Some(Initial::Claimed | Initial::Unknown), _) => observed_receipt(),
            _ => return Ok(()),
        };
        self.store.transaction(|store| {
            if !store.finish_acp_initial(run, receipt)? || !Self::current_acp_initial_run(store, run)? {
                return Ok(());
            }
            let mut task = store.require_task(&run.task)?;
            match receipt {
                Initial::Delivered => {
                    if task.blocked.as_ref().is_some_and(|blocked| blocked.reason == INITIAL_UNKNOWN) {
                        set_lifecycle(&mut task, Status::Running);
                        store.update_task(&task)?;
                        self.event(store, Some(&run.task), Some(&run.id), EventKind::Resumed, Actor::Auto,
                            json!({"operation": "ACP initial delivery", "input_id": format!("initial:{}", run.id)}))?;
                    }
                }
                Initial::Rejected | Initial::Unknown if task.status == Status::Running
                    || task.blocked.as_ref().is_some_and(|blocked| blocked.reason == INITIAL_UNKNOWN) => {
                    self.block_in(store, &mut task, Some(&run.id), Blocked {
                        reason: if receipt == Initial::Rejected { INITIAL_REJECTED } else { INITIAL_UNKNOWN }.into(),
                        detail: Some("The committed worker is retained; no prompt will be retried. Inspect the session or stop the run.".into()),
                        next: vec![],
                    }, Actor::Auto)?;
                }
                _ => (),
            }
            Ok(())
        })
    }

    #[cfg(unix)]
    fn current_acp_initial_run(store: &Store, run: &Run) -> Result<bool> {
        Ok(store
            .latest_run(&run.task, Role::Worker)?
            .is_some_and(|current| {
                current.ended.is_none() && current.id == run.id && current.session == run.session
            }))
    }
}

pub(super) fn send_owner_reply(
    run: &Run,
    text: &str,
    tag: Option<crate::runner::InputTag<'_>>,
) -> Result<crate::runner::pi::SubmitReply> {
    #[cfg(unix)]
    return acp::send_reply(run, text, tag);
    #[cfg(not(unix))]
    {
        let _ = (run, text, tag);
        Err(refuse("ACP reply requires a Unix socket", vec![]))
    }
}

#[cfg(all(unix, test))]
mod tests;
