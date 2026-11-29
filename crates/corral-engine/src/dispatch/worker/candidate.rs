//! ACP's checkout remains fenced against reuse. A submission or gate uses a
//! detached copy of one immutable commit, never commands in the live checkout.

use std::{ffi::OsStr, path::Path, process::Command};

use anyhow::{Context, Result, ensure};

use crate::{
    Actor, Engine, Role, Run, SessionRef, Store, checkout::Checkout, refuse,
    store::acp_initial::Initial,
};

pub(crate) fn is_acp_worker(run: &Run) -> bool {
    run.role == Role::Worker && matches!(run.session, Some(SessionRef::Acp { .. }))
}

impl Engine {
    /// Reserve the board/Git identity without claiming the worker has stopped.
    /// Callers must never write the ACP checkout or start a replacement here.
    pub(crate) fn candidate_locks(&self, id: &str) -> Result<Vec<crate::takeover::CheckoutGuard>> {
        self.try_candidate_locks(id)?
            .ok_or_else(|| refuse(crate::takeover::RESERVED, vec![]))
    }

    pub(crate) fn try_candidate_locks(
        &self,
        id: &str,
    ) -> Result<Option<Vec<crate::takeover::CheckoutGuard>>> {
        if self
            .store
            .latest_run(id, Role::Worker)?
            .as_ref()
            .is_some_and(is_acp_worker)
        {
            return self.try_checkout_locks(id);
        }
        self.try_checkout_writer(id)
    }

    pub(crate) fn capture_acp_candidate(
        &self,
        run: &Run,
    ) -> Result<(String, String, tempfile::TempDir)> {
        if run.ended.is_some()
            || !matches!(
                self.store.acp_initial(run)?,
                Some(Initial::Claimed | Initial::Unknown | Initial::Delivered)
            )
        {
            return Err(refuse(
                "ACP submission requires a committed worker with an admitted initial prompt",
                vec![],
            ));
        }
        if self.actor != Actor::Owner {
            let bound = self.actor == Actor::Agent
                && std::env::var("CORRAL_ACTOR").as_deref() == Ok("agent")
                && std::env::var("CORRAL_TASK").as_deref() == Ok(run.task.as_str())
                && std::env::var("CORRAL_RUN").as_deref() == Ok(run.id.as_str())
                && std::env::var_os("CORRAL_NEXT_ROOT").as_deref() == Some(self.root.as_os_str());
            if !bound {
                return Err(refuse(
                    "ACP submission requires the current bound worker or owner",
                    vec![],
                ));
            }
        }
        #[cfg(unix)]
        super::acp::verify_worker_authority(run)?;
        let checkout = Checkout::from_run(run)?;
        checkout.verify_branch()?;
        require_identity(&self.store, run)?;
        let head = corral_git::rev_sha(&run.worktree, "HEAD").context("read ACP candidate HEAD")?;
        if !corral_git::is_clean(&run.worktree)? {
            return Err(refuse(
                "commit the intended ACP candidate and leave the checkout clean before done",
                vec![],
            ));
        }
        let base = git(&checkout.repo, ["merge-base", &checkout.base_ref(), &head])?
            .trim()
            .to_owned();
        let snapshot = self.acp_candidate_snapshot(run, &head)?;
        checkout.verify_branch()?;
        require_identity(&self.store, run)?;
        if corral_git::rev_sha(&run.worktree, "HEAD")? != head
            || !corral_git::is_clean(&run.worktree)?
        {
            return Err(refuse(
                "the ACP checkout changed while capturing the candidate; submit again",
                vec![],
            ));
        }
        Ok((head, base, snapshot))
    }

    pub(crate) fn acp_candidate_snapshot(&self, run: &Run, sha: &str) -> Result<tempfile::TempDir> {
        ensure!(
            sha.len() == 40 || sha.len() == 64,
            "invalid submitted ACP candidate SHA length"
        );
        ensure!(
            sha.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid submitted ACP candidate SHA"
        );
        let checkout = Checkout::from_run(run)?;
        let format = git(&checkout.repo, ["rev-parse", "--show-object-format"])?;
        let snapshot = tempfile::Builder::new()
            .prefix("acp-candidate-")
            .tempdir_in(&self.state_dir)
            .context("create isolated ACP candidate directory")?;
        let path = snapshot.path();
        git(
            path,
            [
                "init",
                "--quiet",
                "--template=",
                &format!("--object-format={}", format.trim()),
            ],
        )?;
        git(
            path,
            [
                OsStr::new("fetch"),
                OsStr::new("--no-tags"),
                OsStr::new("--no-recurse-submodules"),
                OsStr::new("--"),
                checkout.repo.as_os_str(),
                OsStr::new(sha),
            ],
        )?;
        git(path, ["checkout", "--quiet", "--detach", sha])?;
        ensure!(
            corral_git::rev_sha(path, "HEAD")? == sha,
            "ACP snapshot has unexpected HEAD"
        );
        Ok(snapshot)
    }
}

pub(super) fn require_identity(store: &Store, run: &Run) -> Result<()> {
    #[cfg(unix)]
    {
        use crate::takeover::identity::CheckoutIdentity;
        ensure!(CheckoutIdentity::load(store, run)?.is_some_and(|registered|
            Some(registered) == CheckoutIdentity::capture_worker(run)), "ACP candidate checkout identity changed");
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = (store, run);
        Err(refuse("ACP candidate verification requires Unix", vec![]))
    }
}

fn git<I, S>(cwd: &Path, args: I) -> Result<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    // Imported Git variables, config, templates and hooks must not redirect
    // snapshot creation back to the live checkout or start a second writer.
    let mut command = Command::new("git");
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"GIT_") {
            command.env_remove(name);
        }
    }
    let output = command
        .current_dir(cwd)
        .args(["-c", "core.hooksPath=/dev/null"])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(args)
        .output()
        .context("run Git for ACP candidate")?;
    ensure!(
        output.status.success(),
        "Git could not capture ACP candidate: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
