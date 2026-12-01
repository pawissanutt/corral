//! Small, locally trusted task engine. All persistent operations share SQLite
//! transactions with their events; runners are replaceable at the boundary.
//!
//! Submit operations through [`Engine::apply`]. The daemon and CLI can build read
//! models via [`Store`]; neither needs direct SQL access.

mod artifact_revision;
pub mod artifacts;
mod binary;
pub mod board_plan;
mod checkout;
mod citations;
pub mod config;
mod dispatch;
pub mod error;
pub mod events;
pub mod extension;
pub mod facts;
mod gate_attempts;
#[cfg(target_os = "linux")]
mod gate_fences;
#[cfg(target_os = "linux")]
mod gate_process;
pub mod git_history;
pub mod inbox;
mod land;
mod lens_tasks;
pub mod model;
#[cfg(unix)]
pub mod pi_preferences;
#[cfg(unix)]
pub mod pi_startup;
mod pipeline;
mod project_documents;
pub mod project_files;
mod prompt;
pub mod react;
mod repair_queue;
mod review;
mod review_verdict;
pub mod runner;
mod session_recovery;
pub mod store;
mod sync;
pub mod takeover;
pub mod tasks;
pub mod usage;

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

pub(crate) use binary::binary_path;
pub use binary::pin_binary_path;
pub use citations::ArtifactCitation;
pub use config::Config;
pub use error::{as_refusal, refuse};
pub use model::*;
pub use runner::{LaunchSpec, Runner};
pub use store::Store;

/// Write the resolved launch profile in a private Pi session directory.
pub fn write_profile_file(dir: &Path, profile: &config::ResolvedProfile) -> Result<PathBuf> {
    runner::pi::profile_file::write(dir, profile)
}

pub mod testing {
    pub use crate::runner::FakeRunner;
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum PipelineMode {
    #[default]
    Spawn,
    Inline,
    Off,
}

pub struct Engine {
    pub root: PathBuf,
    pub state_dir: PathBuf,
    pub config: Config,
    pub store: Store,
    pub runner: Box<dyn Runner>,
    pub actor: Actor,
    pub pipeline: PipelineMode,
}

impl Engine {
    pub fn apply(&self, op: Op, force: bool) -> Result<Applied> {
        self.apply_for_owner_transport(op, force, true)
    }

    /// Transport callers must opt into ACP using their peer's negotiated capability.
    pub fn apply_for_owner_transport(
        &self,
        op: Op,
        force: bool,
        acp_worker: bool,
    ) -> Result<Applied> {
        if force
            && !matches!(
                op,
                Op::Move { .. } | Op::Dispatch { .. } | Op::Approve { .. }
            )
        {
            return Err(refuse(
                "this operation does not accept --force",
                vec![Next::run(op)],
            ));
        }
        let mut applied = match op {
            Op::New { task } => applied_task(self.new_task(task)?),
            Op::LensDraft {
                project,
                kind,
                about,
                ready,
            } => applied_task(self.draft_lens(&project, &kind, &about, ready)?),
            Op::LensRepair { project, id, ready } => {
                applied_task(self.repair_lens(&project, &id, ready)?)
            }
            Op::Edit { id, edit } => applied_task(self.edit_task(&id, edit)?),
            Op::Comment { id, text } => applied_task(self.comment(&id, &text)?),
            Op::Move { id, status } => applied_task(self.move_task(&id, status, force)?),
            Op::Dispatch {
                id,
                profile,
                base,
                acp_mode,
            } => {
                let run = self.dispatch_as(
                    &id,
                    profile.as_deref(),
                    base.as_deref(),
                    force,
                    self.actor,
                    dispatch::DispatchAcp {
                        enabled: acp_worker,
                        mode: acp_mode.as_deref(),
                    },
                )?;
                self.applied_for(&id, Some(run))?
            }
            Op::Reply { id, text, block } => {
                self.applied_for(&id, Some(self.reply_to(&id, block, &text, &[])?))?
            }
            Op::Stop { id } => self.applied_for(&id, Some(self.stop(&id)?))?,
            Op::Retry {
                id,
                profile,
                fresh,
                note,
            } => {
                let run = self.retry(&id, profile.as_deref(), fresh, note.as_deref())?;
                self.applied_for(&id, Some(run))?
            }
            Op::Done { id, summary } => {
                let run = self.done(&id, &summary)?;
                let run = run
                    .map(|run| self.store.get_run(&id, &run.id))
                    .transpose()?
                    .flatten();
                self.applied_for(&id, run)?
            }
            Op::Gate { id } => {
                let check = self.gate(&id)?;
                let mut applied = self.applied_for(&id, None)?;
                applied.artifact = check
                    .log
                    .as_deref()
                    .map(|log| self.store.get_artifact(log))
                    .transpose()?
                    .flatten();
                applied
            }
            Op::CancelGate { id, attempt } => {
                self.cancel_gate(&id, &attempt)?;
                self.applied_for(&id, None)?
            }
            Op::Review { id, profile } => {
                let run = self.review(&id, profile.as_deref())?;
                self.applied_for(&id, Some(run))?
            }
            Op::Verdict { id, approve, notes } => {
                self.applied_for(&id, self.verdict(&id, approve, notes.as_deref())?)?
            }
            Op::Changes { id, text } => self.applied_for(&id, self.changes(&id, &text)?)?,
            Op::Approve { id, onto } => {
                let run = self.approve(&id, onto.as_deref(), force)?;
                self.applied_for(&id, self.store.get_run(&id, &run.id)?)?
            }
            Op::Drop { id } => applied_task(self.drop_task(&id)?),
            Op::Reopen { id } => applied_task(self.reopen(&id)?),
            Op::ArtifactAdd {
                id,
                path,
                kind,
                title,
            } => {
                let mut applied = self.applied_for(&id, None)?;
                applied.artifact = Some(self.add_artifact(&id, &path, kind, title.as_deref())?);
                applied
            }
            Op::UsageAdd { usage } => {
                self.report_usage(usage)?;
                Applied::default()
            }
            Op::Document(op) => {
                self.apply_document(op)?;
                Applied::default()
            }
            Op::InboxHandoff { handoff } => inbox_applied(self.inbox_handoff(handoff)?),
            Op::InboxRead { id, read } => inbox_applied(self.inbox_read(&id, read)?),
            Op::InboxAcknowledge { id } => inbox_applied(self.inbox_acknowledge(&id)?),
            Op::InboxProposePlacement { proposal } => {
                inbox_applied(self.inbox_propose_placement(proposal)?)
            }
            Op::InboxDecidePlacement { id, decision } => {
                inbox_applied(self.inbox_decide_placement(&id, decision)?)
            }
            Op::Sync => {
                self.sync()?;
                Applied::default()
            }
        };
        applied.seq = self.store.latest_seq()?;
        Ok(applied)
    }

    fn applied_for(&self, id: &str, run: Option<Run>) -> Result<Applied> {
        Ok(Applied {
            task: Some(self.store.require_task(id)?),
            run,
            ..Applied::default()
        })
    }

    pub fn init(root: impl AsRef<Path>, first_id: Option<u32>) -> Result<Self> {
        let root = root
            .as_ref()
            .canonicalize()
            .context("resolve workspace root for initialization")?;
        let state_dir = root.join(".corral-next");
        if state_dir.exists() {
            return Err(refuse(
                "workspace already has .corral-next; use corral list --all",
                vec![],
            ));
        }
        fs::create_dir(&state_dir).context("create .corral-next state directory")?;
        for directory in ["blobs/sha256", "runs", "locks"] {
            fs::create_dir_all(state_dir.join(directory))
                .with_context(|| format!("create state directory {directory}"))?;
        }
        let config = Config::default();
        fs::write(state_dir.join("corral.toml"), include_str!("starter.toml"))
            .context("write initial configuration")?;
        let store = Store::open(&state_dir.join("corral.db"))?;
        if let Some(first_id) = first_id {
            store.set_first_id(first_id)?;
        }
        let runner = select_runner(&config)?;
        Ok(Self {
            root,
            state_dir,
            config,
            store,
            runner,
            actor: actor_from_env(),
            pipeline: PipelineMode::Spawn,
        })
    }

    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        Self::open_with(root.as_ref(), None, false)
    }

    pub fn open_with_runner(root: impl AsRef<Path>, runner: Box<dyn Runner>) -> Result<Self> {
        Self::open_with(root.as_ref(), Some(runner), false)
    }

    /// Open an engine view without running schema setup or allowing database writes.
    pub fn open_read_only(root: impl AsRef<Path>) -> Result<Self> {
        Self::open_with(root.as_ref(), None, true)
    }

    pub(crate) fn live_session<'a>(&self, run: &'a Run) -> Result<Option<&'a SessionRef>> {
        let Some(session) = run.session.as_ref().filter(|_| run.ended.is_none()) else {
            return Ok(None);
        };
        let live = if matches!(session, SessionRef::Acp { .. }) {
            runner::acp::observe_run(run).map(|_| true)
        } else {
            self.session_runner().is_live(session)
        }
        .with_context(|| format!("read session {}:{}", run.task, run.id))?;
        Ok(live.then_some(session))
    }

    /// Route existing hosted sessions through the v2 bridge and ordinary sessions
    /// through the placement runner. `start` on this adapter is Pi-only.
    pub fn session_runner(&self) -> runner::pi::PiRunner<'_> {
        runner::pi::PiRunner::new(self.runner.as_ref())
    }

    fn open_with(root: &Path, runner: Option<Box<dyn Runner>>, read_only: bool) -> Result<Self> {
        let root = root.canonicalize().context("resolve workspace root")?;
        let state_dir = root.join(".corral-next");
        if !state_dir.join("corral.db").is_file() {
            return Err(refuse(
                "workspace is not initialized; run corral init",
                vec![],
            ));
        }
        let config = Config::load(&state_dir.join("corral.toml"))?;
        let database = state_dir.join("corral.db");
        let store = if read_only {
            Store::open_read_only(&database)?
        } else {
            Store::open(&database)?
        };
        let runner = match runner {
            Some(runner) => runner,
            None => select_runner(&config)?,
        };
        Ok(Self {
            root,
            state_dir,
            config,
            store,
            runner,
            actor: actor_from_env(),
            pipeline: PipelineMode::Spawn,
        })
    }

    pub fn discover_root(start_dir: &Path, explicit: Option<&Path>) -> Result<PathBuf> {
        discover_root(start_dir, explicit)
    }
}

fn applied_task(task: Task) -> Applied {
    Applied {
        task: Some(task),
        ..Applied::default()
    }
}

fn inbox_applied(item: corral_types::inbox::InboxItem) -> Applied {
    Applied {
        inbox: Some(item),
        ..Applied::default()
    }
}

fn select_runner(config: &Config) -> Result<Box<dyn Runner>> {
    match config.runner.mode.as_str() {
        "herdr" => {
            let session = config
                .runner
                .herdr_session
                .as_ref()
                .filter(|name| !name.is_empty())
                .cloned();
            Ok(Box::new(runner::HerdrRunner::new(
                corral_herdr::Herdr::new(session),
            )))
        }
        "process" => Ok(Box::new(runner::ProcessRunner)),
        mode => Err(refuse(
            format!(
                "unknown runner {mode:?}; set runner.mode to herdr or process in .corral-next/corral.toml"
            ),
            vec![],
        )),
    }
}

pub fn discover_root(start_dir: &Path, explicit: Option<&Path>) -> Result<PathBuf> {
    let selected = explicit
        .map(Path::to_path_buf)
        .or_else(|| std::env::var_os("CORRAL_NEXT_ROOT").map(PathBuf::from));
    if let Some(root) = selected {
        let root = if root.is_absolute() {
            root
        } else {
            start_dir.join(root)
        };
        return root
            .canonicalize()
            .context("resolve explicit workspace root");
    }
    let start = start_dir
        .canonicalize()
        .context("resolve discovery directory")?;
    start
        .ancestors()
        .find(|ancestor| ancestor.join(".corral-next").is_dir())
        .map(Path::to_path_buf)
        .ok_or_else(|| refuse("no ancestor contains .corral-next; run corral init", vec![]))
}

#[cfg(test)]
mod lifecycle_tests;
#[cfg(test)]
mod tests;
