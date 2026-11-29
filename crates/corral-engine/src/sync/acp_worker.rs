use anyhow::Result;
use serde_json::json;

use crate::{
    Actor, Blocked, Engine, Run, Status, Store, events::EventKind, store::acp_initial::Initial,
    tasks::set_lifecycle,
};

const UNREACHABLE: &str = "ACP worker unavailable; checkout writer release unconfirmed";

impl Engine {
    pub(super) fn reconcile_acp_worker(
        &self,
        store: &Store,
        run: &Run,
        unreachable: bool,
    ) -> Result<()> {
        // Before the handshake, only initial delivery reconciliation owns the
        // task's disposition. A lost host after it is never a successful turn,
        // submission, or permission to start another writer.
        if store.acp_initial(run)? != Some(Initial::Delivered) {
            return Ok(());
        }
        let mut task = store.require_task(&run.task)?;
        if unreachable && task.status == Status::Running {
            self.block_in(
                store,
                &mut task,
                Some(&run.id),
                Blocked {
                    reason: UNREACHABLE.into(),
                    detail: None,
                    next: vec![],
                },
                Actor::Auto,
            )?;
        } else if !unreachable
            && task
                .blocked
                .as_ref()
                .is_some_and(|b| b.reason == UNREACHABLE)
        {
            set_lifecycle(&mut task, Status::Running);
            store.update_task(&task)?;
            self.event(
                store,
                Some(&run.task),
                Some(&run.id),
                EventKind::Resumed,
                Actor::Auto,
                json!({"operation": "reconnected to committed ACP worker"}),
            )?;
        }
        Ok(())
    }
}
