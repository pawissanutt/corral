use std::{io::Write, path::Path};

use anyhow::{Context, Result};
use corral_engine::{Applied, Engine, Op};
use serde_json::json;

use crate::output::{Output, PendingVerdictView, TaskView};

pub(crate) fn show(engine: &Engine, out: &mut Output<'_>, id: &str) -> Result<()> {
    // The observation may reconcile an attempt and commit its check before the snapshot.
    let gate_attempt = engine.latest_gate_attempt(id)?;
    let view = engine.store.read_snapshot(|| {
        let task = engine.store.require_task(id)?;
        let pending_review_verdict = engine
            .pending_review_verdict(&task)?
            .map(|pending| {
                let root = engine
                    .root
                    .to_str()
                    .context("workspace root is not UTF-8")?;
                let retry = shlex::try_join([
                    out.program,
                    "--root",
                    root,
                    "review-verdict",
                    &pending.task,
                    &pending.run,
                    &pending.request,
                ])
                .context("format verdict retry command")?;
                Ok::<_, anyhow::Error>(PendingVerdictView { pending, retry })
            })
            .transpose()?;
        Ok(TaskView {
            references: engine.artifact_references(&task.body),
            worker_route: engine.config.worker_route_preview(&task),
            task,
            runs: engine.store.list_runs(id)?,
            checks: engine.store.list_latest_checks(id)?,
            artifacts: engine.list_artifacts(Some(id))?,
            pending_review_verdict,
            gate_attempt,
        })
    })?;
    out.show(&view)
}

pub(crate) fn sync_watch_pass(root: &Path) -> Result<Applied> {
    // Keep admissions on the current workspace policy, as the daemon does.
    Engine::open(root)?.apply(Op::Sync, false)
}

pub(crate) fn review_verdict(
    engine: &Engine,
    out: &mut Output<'_>,
    task: &str,
    run: &str,
    request: &str,
) -> Result<()> {
    engine.record_review_verdict(task, run, request)?;
    out.value(&json!({"recorded": true}), |out, _| {
        writeln!(out, "Verdict recorded for {task} {run}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_pass_refuses_to_sync_with_unreadable_config() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let engine = Engine::init(root, None)?;
        sync_watch_pass(root)?;
        std::fs::write(engine.state_dir.join("corral.toml"), "[routing_labels.")?;
        assert!(sync_watch_pass(root).is_err());
        Ok(())
    }
}
