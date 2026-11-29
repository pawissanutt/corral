use std::path::Path;

use anyhow::{Context, Result};

use crate::{Engine, Next, Op, Status, Task, as_refusal, refuse};

impl Engine {
    pub(crate) fn profile_choices(
        &self,
        error: anyhow::Error,
        op: impl Fn(String) -> Op,
        force: bool,
    ) -> anyhow::Error {
        if let Some(refusal) = as_refusal(&error) {
            // Routing may offer tag edits, not profile overrides. Keep those
            // suggestions; only Dispatch commands need rebinding to this call.
            if refusal
                .next
                .iter()
                .any(|next| !matches!(next.op, Op::Dispatch { .. }))
            {
                return error;
            }
            return refuse(
                &refusal.reason,
                self.config
                    .profiles
                    .keys()
                    .map(|name| {
                        let op = op(name.clone());
                        if force {
                            Next::force(op)
                        } else {
                            Next::run(op)
                        }
                    })
                    .collect(),
            );
        }
        error
    }
}

pub(super) fn dispatch_next(task: &Task) -> Next {
    let id = task.id.clone();
    if matches!(task.status, Status::Backlog | Status::Ready) {
        Next::run(Op::Dispatch {
            id,
            profile: None,
            base: None,
            acp_mode: None,
        })
    } else {
        let op = Op::Move {
            id,
            status: Status::Backlog,
        };
        if task.status == Status::Idea {
            Next::run(op)
        } else {
            Next::force(op)
        }
    }
}

pub(super) fn resolve_base(
    repo: &Path,
    task_branch: &str,
    configured: Option<&str>,
    retry: impl Fn(String) -> Op,
    force: bool,
) -> Result<String> {
    let selected = match configured {
        Some(branch) => Some(branch.to_owned()),
        None => corral_git::default_branch(repo).context("discover repository default branch")?,
    };
    let reason = match selected {
        Some(branch) if branch == task_branch => {
            format!("task branch {branch:?} cannot be its own base; choose a branch with --base")
        }
        Some(branch) => {
            if corral_git::local_branch_exists(repo, &branch)
                .context("check dispatch base branch")?
            {
                return Ok(branch);
            }
            format!("base branch {branch:?} does not exist; choose a local branch with --base")
        }
        None => "project checkout has a detached HEAD; choose a branch with --base".into(),
    };
    let next = corral_git::local_branches(repo)?
        .into_iter()
        .filter(|branch| branch != task_branch)
        .map(|branch| Next {
            op: retry(branch),
            force,
        })
        .collect();
    Err(refuse(reason, next))
}
