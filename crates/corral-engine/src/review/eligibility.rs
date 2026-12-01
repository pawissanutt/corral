use anyhow::Result;

use crate::{
    Actor, Blocked, Engine, Next, Op, Run, Store, Task, config::Job,
    runner::acp::UNCONFIRMED_WRITER,
};

pub(super) const ACP_REVIEW_DISABLED: &str = "ACP reviewer disabled";
const ACP_REVIEW_REQUIREMENTS: &str = "Missing verified read-only candidate access, authentication isolation from owner credentials, state and sockets, and a structured SHA/round-bound verdict receipt.";

impl Engine {
    pub(super) fn is_acp_review_profile(&self, name: &str) -> bool {
        self.config.profiles.get(name).is_some_and(|profile| {
            !profile
                .kind(self.config.harnesses.get(&profile.harness))
                .runs(Job::Reviewer)
        })
    }

    pub(super) fn acp_reviewer_block(&self, id: &str, profile: &str, fenced: bool) -> Blocked {
        // An argv sandbox flag, a negotiated plan mode and turning off client FS
        // capabilities are not a verified read-only mount or authentication fence.
        let (action, next) = if fenced {
            (UNCONFIRMED_WRITER, vec![])
        } else {
            let next = self
                .config
                .profiles
                .keys()
                .filter(|name| !self.is_acp_review_profile(name))
                .map(|name| {
                    Next::run(Op::Review {
                        id: id.into(),
                        profile: Some(name.clone()),
                    })
                })
                .collect();
            (
                "Use review --profile with a Pi or legacy profile, or change the project's reviewer profile",
                next,
            )
        };
        Blocked {
            reason: ACP_REVIEW_DISABLED.into(),
            detail: Some(format!(
                "Profile {profile:?}: {ACP_REVIEW_REQUIREMENTS} {action}."
            )),
            next,
        }
    }

    // The ACP worker pipeline can capture gate input, but the resulting copy is
    // not a reviewer sandbox. No reviewer may use the still-fenced checkout.
    pub(crate) fn block_fenced_candidate_review(
        &self,
        store: &Store,
        task: &mut Task,
        worker: &Run,
        profile: &str,
    ) -> Result<()> {
        let block = if self.is_acp_review_profile(profile) {
            self.acp_reviewer_block(&task.id, profile, true)
        } else {
            Blocked {
                reason: "review requires a released ACP checkout".into(),
                detail: Some(UNCONFIRMED_WRITER.into()),
                next: vec![],
            }
        };
        self.block_in(store, task, Some(&worker.id), block, Actor::Auto)
    }
}
