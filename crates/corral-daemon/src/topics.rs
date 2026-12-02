//! Acknowledged observations, one page in flight per subscription.
mod app;
pub(crate) use app::TerminalCache;
pub(crate) use app::{SessionLive, join_session_live, start_session_live};

use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use corral_protocol::{
    self as wire,
    frame::{Frame, FrameKind},
    rpc,
    subscription::{SubAck, SubClose, SubOpen, SubReset, Topic},
};
use serde::Serialize;

use crate::{
    app::dispatch,
    conn::{Conn, PendingOperations},
    state::Shared,
    views::SystemFeatures,
    wake::{RowWatch, Waker},
};

pub(crate) struct Subscriptions<'a> {
    shared: &'a Shared,
    rows: Vec<app::Subscriber>,
    terminals: app::TerminalTopics,
    sessions: app::SessionTopics,
    // Only the connection loop writes frames, including deferred RPC replies.
    pub(crate) acp_probe: crate::config::acp_probe::Pending,
    pub(crate) compaction: dispatch::PendingCompaction,
    pub(crate) model_discovery: crate::config::pi_hosted_tool_models::Pending,
    pub(crate) operations: PendingOperations,
    waker: Option<Arc<Waker>>,
    row_watch: Option<Arc<RowWatch>>,
    tasks_delta: bool,
    landing_activity: bool,
    tasks_revision: u64,
    acp_settings: bool,
    acp_worker: bool,
    session_acp: bool,
    session_fleet: bool,
    session_state: bool,
    session_transcript: bool,
    build_rows: bool,
    system: bool,
    artifact_diagram: bool,
    artifact_diagram_compare: bool,
    host: bool,
    system_features: SystemFeatures,
}

impl<'a> Subscriptions<'a> {
    pub fn new(shared: &'a Shared) -> Self {
        Self {
            shared,
            rows: Vec::new(),
            terminals: app::TerminalTopics::default(),
            sessions: app::SessionTopics::default(),
            compaction: Default::default(),
            model_discovery: Default::default(),
            operations: Default::default(),
            waker: None,
            row_watch: None,
            tasks_delta: false,
            landing_activity: false,
            tasks_revision: 0,
            acp_settings: false,
            acp_worker: false,
            session_acp: false,
            acp_probe: Default::default(),
            session_fleet: false,
            session_state: false,
            session_transcript: false,
            build_rows: false,
            system: false,
            artifact_diagram: false,
            artifact_diagram_compare: false,
            host: false,
            system_features: SystemFeatures::default(),
        }
    }

    pub(crate) fn set_capabilities(&mut self, caps: &[String]) {
        let tasks_delta = caps.iter().any(|cap| cap == wire::TASKS_V1)
            && caps.iter().any(|cap| cap == wire::TASKS_DELTA_V1);
        if self.tasks_delta != tasks_delta {
            // Finish the in-flight ACK before resetting a subscriber with the old mode.
            for sub in self.rows.iter_mut().filter(|sub| sub.topic == Topic::Tasks) {
                sub.reset_on_next_page();
            }
            self.tasks_delta = tasks_delta;
        }
        self.landing_activity = caps.iter().any(|cap| cap == wire::app::ACTIVITY_LANDING_V1);
        self.acp_settings = caps.iter().any(|cap| cap == wire::app::ACP_SETTINGS_V1);
        self.session_fleet = caps.iter().any(|cap| cap == wire::app::SESSION_FLEET_V1);
        self.session_transcript = caps
            .iter()
            .any(|cap| cap == wire::app::SESSION_TRANSCRIPT_V1);
        self.session_state = caps.iter().any(|cap| cap == wire::app::SESSION_STATE_V1);
        self.build_rows = caps.iter().any(|cap| cap == wire::app::BUILD_V1);
        self.system = caps.iter().any(|cap| cap == wire::app::SYSTEM_V1);
        self.artifact_diagram = caps.iter().any(|cap| cap == wire::app::ARTIFACT_DIAGRAM_V1);
        self.artifact_diagram_compare = self.artifact_diagram
            && caps
                .iter()
                .any(|cap| cap == wire::app::ARTIFACT_DIAGRAM_COMPARE_V1);
        self.host = caps.iter().any(|cap| cap == wire::host::HOST_V1);
        self.system_features = SystemFeatures {
            runtime: self.system && caps.iter().any(|cap| cap == wire::app::SYSTEM_RUNTIME_V1),
            entries: self.system && caps.iter().any(|cap| cap == wire::app::SYSTEM_ENTRIES_V1),
            lenses: self.system && caps.iter().any(|cap| cap == wire::app::SYSTEM_LENSES_V2),
            data: self.system && caps.iter().any(|cap| cap == wire::app::SYSTEM_DATA_V1),
        };
        if !self.system {
            self.rows.retain(|sub| sub.topic != Topic::System);
        }
        if !self.host {
            self.rows.retain(|sub| sub.topic != Topic::Host);
        }
    }

    pub(crate) fn set_negotiated_acp(&mut self, welcome: &wire::Welcome) {
        self.session_acp = welcome.caps.iter().any(|cap| cap == wire::SESSION_ACP_V1);
        self.acp_worker = welcome
            .caps
            .iter()
            .any(|cap| cap == wire::app::ACP_WORKER_V1);
        let acp_workbench = self.session_acp
            && welcome
                .caps
                .iter()
                .any(|cap| cap == wire::app::ACP_WORKBENCH_V1);
        if self.sessions.acp_workbench != acp_workbench {
            // A new HELLO must not continue a pinned project walk from the previous view.
            for sub in self
                .rows
                .iter_mut()
                .filter(|sub| sub.topic == Topic::Projects)
            {
                sub.reset_on_next_page();
            }
            self.sessions.acp_workbench = acp_workbench;
        }
    }

    pub(crate) fn activity_kind_to_omit(&self) -> Option<corral_types::EventKind> {
        (!self.landing_activity).then_some(corral_types::EventKind::Landing)
    }

    pub(crate) fn has_acp_workbench(&self) -> bool {
        self.sessions.acp_workbench
    }

    pub(crate) fn has_acp_worker(&self) -> bool {
        self.acp_worker
    }

    pub(crate) fn has_session_acp(&self) -> bool {
        self.session_acp
    }

    pub(crate) fn has_acp_settings(&self) -> bool {
        self.acp_settings
    }

    pub(crate) fn has_system(&self) -> bool {
        self.system
    }

    pub(crate) fn has_artifact_diagram(&self) -> bool {
        self.artifact_diagram
    }

    pub(crate) fn has_artifact_diagram_compare(&self) -> bool {
        self.artifact_diagram_compare
    }

    pub(crate) fn system_features(&self) -> SystemFeatures {
        self.system_features
    }

    pub fn open(&mut self, open: SubOpen) -> Result<()> {
        if open.topic == Topic::Terminal {
            return self.terminals.open(self.shared, open);
        }
        if open.topic == Topic::Session {
            let waker = self.ensure_waker()?;
            return self.sessions.open(self.shared, open, &waker);
        }
        ensure!(open.scope.is_none(), "topic does not take a scope");
        ensure!(
            open.topic != Topic::System || self.system,
            "system.v1 required"
        );
        ensure!(open.topic != Topic::Host || self.host, "host.v1 required");
        ensure!(
            matches!(
                open.topic,
                Topic::Health
                    | Topic::Tasks
                    | Topic::Plans
                    | Topic::Projects
                    | Topic::System
                    | Topic::Agents
                    | Topic::Assistant
                    | Topic::Usage
                    | Topic::Settings
                    | Topic::Host
            ),
            "unsupported topic"
        );
        // Host samples are timer-driven. Revision-backed topics share one connection watch.
        if open.topic != Topic::Host && self.row_watch.is_none() {
            let waker = self.ensure_waker()?;
            self.row_watch = Some(self.shared.row_wakes.watch(waker));
        }
        self.rows.retain(|sub| sub.topic != open.topic);
        // A late ACK from a retired Tasks walk must not establish a new patch baseline.
        let patch_after =
            (self.tasks_delta && open.topic == Topic::Tasks).then_some(self.tasks_revision);
        self.rows
            .push(app::Subscriber::new(self.shared.epoch(), open, patch_after));
        Ok(())
    }

    pub fn ack(&mut self, ack: SubAck) -> Result<()> {
        if ack.topic == Topic::Terminal {
            return self.terminals.ack(ack);
        }
        if ack.topic == Topic::Session {
            return self.sessions.ack(ack);
        }
        ensure!(ack.scope.is_none(), "topic does not take a scope");
        self.rows
            .iter_mut()
            .find(|sub| sub.topic == ack.topic)
            .context("topic is not open")?
            .ack(ack.cursor)
    }

    pub fn close(&mut self, close: SubClose) {
        if close.topic == Topic::Terminal {
            self.terminals.close(close.scope);
        } else if close.topic == Topic::Session {
            self.sessions.close(close.scope);
        } else if close.scope.is_none() {
            self.rows.retain(|sub| sub.topic != close.topic);
        }
    }

    /// Ends the connection's wait for input when a publisher has work for it.
    pub(crate) fn waker(&self) -> Option<Arc<Waker>> {
        self.waker.clone()
    }

    pub(crate) fn ensure_waker(&mut self) -> Result<Arc<Waker>> {
        if let Some(waker) = &self.waker {
            return Ok(Arc::clone(waker));
        }
        let waker = Arc::new(Waker::new().context("opening the connection wake signal")?);
        self.waker = Some(Arc::clone(&waker));
        Ok(waker)
    }

    pub fn flush(&mut self, conn: &mut dyn Conn) -> Result<()> {
        // Before the buffers are read: what is published from here on wakes the next wait.
        if let Some(waker) = &self.waker {
            waker.clear();
            if let Some(watch) = &self.row_watch {
                watch.rearm();
            }
            self.operations.flush(self.shared, waker, |id, outcome| {
                dispatch::respond_op(conn, id, outcome)
            })?;
        }
        self.acp_probe.flush(self.shared, conn)?;
        self.compaction.flush(conn)?;
        self.model_discovery.flush(conn)?;
        let acp_workbench = self.has_acp_workbench();
        let mut i = 0;
        while i < self.rows.len() {
            let sub = &mut self.rows[i];
            let result = sub.next(self.shared, self.build_rows, acp_workbench);
            let close = match result {
                Ok(Some((frame, close))) => {
                    conn.send_frame(&frame).context("pushing topic frame")?;
                    if sub.topic == Topic::Tasks {
                        self.tasks_revision = self.tasks_revision.max(sub.revision());
                    }
                    close
                }
                Ok(None) => false,
                Err(error) => {
                    conn.send_frame(&reset(sub.topic, self.shared.epoch())?)?;
                    let mut message = format!("{error:#}");
                    message.truncate(message.floor_char_boundary(1024));
                    crate::conn::error(
                        conn,
                        serde_json::Value::Null,
                        rpc::ErrorCode::Unavailable,
                        &message,
                    )?;
                    true
                }
            };
            if close {
                self.rows.remove(i);
            } else {
                i += 1;
            }
        }
        // Drop interest after the last close, reset, or capability removal, before parking.
        if self.row_watch.is_some() && !self.rows.iter().any(|sub| sub.topic != Topic::Host) {
            self.row_watch = None;
        }
        self.terminals.flush(self.shared, conn)?;
        self.sessions.flush(
            self.shared,
            conn,
            self.session_fleet,
            self.session_state,
            self.session_transcript,
        )
    }
}

fn reset(topic: Topic, epoch: u64) -> Result<Frame> {
    notification(
        wire::SUB_RESET,
        SubReset {
            topic,
            epoch,
            scope: None,
        },
    )
}

pub(crate) fn notification(method: &str, params: impl Serialize) -> Result<Frame> {
    let payload = serde_json::to_vec(&rpc::Notification {
        jsonrpc: rpc::JSONRPC.into(),
        method: method.into(),
        params,
    })
    .context("encoding subscription notification")?;
    Ok(Frame {
        kind: FrameKind::Control,
        stream: 0,
        payload,
    })
}
