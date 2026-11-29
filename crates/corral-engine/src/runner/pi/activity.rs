//! Reconnect-safe observations and tagged delivery for board obligations.

#[cfg(target_os = "linux")]
use super::task_host;
use super::{
    Client, Disposition, InputTag, Origin, PiRefusal, PiRunner, Runner, SessionRef, SessionStatus,
    UncertainSubmit, request_id, unavailable,
};
use crate::refuse;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io;

#[derive(Serialize, Deserialize)]
pub(crate) struct Pickup {
    pub input_id: String,
    pub rejected: bool,
    pub before_turn: Option<u64>,
}

#[derive(Deserialize)]
struct State {
    paused: bool,
    turn: Turn,
    owner_questions: Vec<Question>,
    last_error: Option<String>,
    activity: Option<Activity>,
}

#[derive(Deserialize)]
pub(crate) struct Activity {
    pub settled: bool,
    pub busy: bool,
    pub waiting: bool,
    pub turn: u64,
    pub inputs: std::collections::HashMap<String, InputState>,
    pub reminder_epoch: Option<String>,
    pub reminder_revision: Option<u64>,
    /// Filled from the same observation's owner questions, not sent by the host.
    #[serde(skip)]
    pub question: Option<HostQuestion>,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum InputState {
    Pending { quiet_ms: u64 },
    Applied,
    Failed { turn: u64 },
}

#[derive(Deserialize)]
struct Turn {
    open: bool,
}

#[derive(Deserialize)]
struct Question {
    question: String,
    /// The card that holds it; absent from older hosts.
    #[serde(default)]
    card: Option<String>,
    /// Whether it is a tool approval; absent from older hosts, which may send an approval's
    /// command in `question`, so only an explicit `false` lets its words be kept.
    #[serde(default)]
    approval: Option<bool>,
}

#[derive(Debug)]
pub(crate) struct ReminderNotSent;

impl std::fmt::Display for ReminderNotSent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("connect to Pi worker before sending reminder")
    }
}

impl Client<'_> {
    /// Reserve a reminder against this exact live host and settled turn. The
    /// short deadline bounds the engine writer lock held at admission time.
    pub(crate) fn remind_worker(
        &self,
        text: &str,
        input_id: &str,
        turn: u64,
        epoch: &str,
        revision: Option<u64>,
    ) -> Result<super::SubmitReply> {
        #[cfg(unix)]
        {
            use std::time::{Duration, Instant};

            use anyhow::{Context, ensure};
            const WINDOW_MS: i64 = 1_000;
            let deadline = Instant::now() + Duration::from_millis(WINDOW_MS as u64);
            let expires_at_ms = jiff::Timestamp::now().as_millisecond() + WINDOW_MS;
            self.require_pi()?;
            let stream =
                super::super::socket::connect(self.socket, deadline).context(ReminderNotSent)?;
            let mut args = json!({"text": text, "input_id": input_id, "turn": turn, "epoch": epoch,
                "expires_at_ms": expires_at_ms});
            if let Some(revision) = revision {
                args["revision"] = json!(revision);
            }
            let reply: super::SubmitReply =
                Self::request_on(stream, "remind_worker", args, deadline)?;
            ensure!(
                reply.input.as_deref() == Some(input_id),
                "Pi did not acknowledge the reminder input ID"
            );
            Ok(reply)
        }
        #[cfg(not(unix))]
        {
            let _ = (text, input_id, turn, epoch, revision);
            anyhow::bail!("Pi worker reminders require Unix sockets")
        }
    }
}

/// The host's first pending owner question, as its card answers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HostQuestion {
    pub card: String,
    pub approval: bool,
}

/// What a block keeps of a tool approval: its command or file preview stays on the live card.
const APPROVAL_EXCERPT: &str = "The worker asks to approve a tool call; answer it on its card.";

impl PiRunner<'_> {
    /// Read status and, for Pi, the pause flag from the same host observation.
    pub fn observe(&self, session: &SessionRef) -> Result<(SessionStatus, Option<bool>)> {
        self.observe_activity(session)
            .map(|(status, paused, _)| (status, paused))
    }

    pub(crate) fn observe_activity(
        &self,
        session: &SessionRef,
    ) -> Result<(SessionStatus, Option<bool>, Option<Activity>)> {
        let (socket, inner, _dir) = match session {
            SessionRef::Pi { socket, inner, dir } => (socket, inner, dir),
            SessionRef::Acp { .. } => {
                return Ok((crate::runner::acp::observe(session, None)?, None, None));
            }
            SessionRef::Herdr { .. } | SessionRef::Process { .. } => {
                return Ok((self.inner.status(session)?, None, None));
            }
        };
        let state: State = match Client::new(socket).request("get_state", json!({})) {
            Ok(state) => state,
            #[cfg(target_os = "linux")]
            Err(error)
                if error.downcast_ref::<io::Error>().is_some_and(|e| {
                    matches!(
                        e.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                    )
                }) && task_host::confirmed_absent(_dir, socket) =>
            {
                return Ok((SessionStatus::Gone, None, None));
            }
            Err(error) if unavailable(&error) => {
                return Ok((self.inner.status(inner)?, None, None));
            }
            Err(error) => return Err(error),
        };
        let question = state.owner_questions.into_iter().next();
        let mut activity = state.activity;
        if let (
            Some(activity),
            Some(Question {
                card: Some(card),
                approval,
                ..
            }),
        ) = (activity.as_mut(), question.as_ref())
        {
            activity.question = Some(HostQuestion {
                card: card.clone(),
                approval: *approval != Some(false),
            });
        }
        let status = if let Some(question) = question {
            SessionStatus::Blocked {
                excerpt: if question.approval != Some(false) {
                    APPROVAL_EXCERPT.to_owned()
                } else {
                    question.question
                },
            }
        } else if state.turn.open {
            SessionStatus::Working
        } else if !state.paused
            && let Some(excerpt) = state.last_error
        {
            SessionStatus::Blocked { excerpt }
        } else {
            SessionStatus::Idle
        };
        Ok((status, Some(state.paused), activity))
    }

    /// Tag board obligations without mistaking a queue acknowledgement for pickup.
    /// An explicit rejection is evidence; an I/O error is not a rejection.
    pub(crate) fn send_obligation(
        &self,
        session: &SessionRef,
        text: &str,
        origin: Origin,
    ) -> Result<Option<Pickup>> {
        let (socket, dir) = match session {
            SessionRef::Pi { socket, dir, .. } => (socket, dir),
            SessionRef::Acp { .. } => return Err(crate::runner::acp::bound_input_unavailable()),
            SessionRef::Herdr { .. } | SessionRef::Process { .. } => {
                self.inner.send(session, text, origin)?;
                return Ok(None);
            }
        };
        let before_turn = self
            .observe_activity(session)
            .ok()
            .and_then(|(_, _, activity)| activity)
            .map(|activity| activity.turn);
        let id = format!("board-{}", request_id());
        let reply = Client::with_dir(socket, dir).submit(
            text,
            origin,
            Some(InputTag {
                input_id: &id,
                to: None,
                typed_at: None,
                device: None,
                follow_up: false,
                attachments: &[],
            }),
        );
        let rejected = match reply {
            Ok(reply) => {
                reply.disposition == Disposition::Rejected
                    && reply.input.as_deref() == Some(id.as_str())
            }
            Err(error)
                if error.downcast_ref::<PiRefusal>().is_some_and(|refusal| {
                    matches!(refusal.code.as_str(), "busy" | "starting" | "bad_input")
                }) =>
            {
                true
            }
            // The frame may have arrived without a usable acknowledgement. Retain
            // its ID through timeouts, malformed frames and post-admission errors.
            Err(error) if error.is::<UncertainSubmit>() => false,
            Err(error) if unavailable(&error) => {
                return Err(refuse(
                    "session has no running Pi host; relaunch it first",
                    Vec::new(),
                ));
            }
            Err(error) => return Err(error),
        };
        Ok(Some(Pickup {
            input_id: id,
            rejected,
            before_turn,
        }))
    }

    /// An older Pi host can answer but fail to fit its diagnostic state in a frame.
    /// Its refusal proves liveness, not a lifecycle status. Never use this in reconciliation.
    pub(crate) fn is_live(&self, session: &SessionRef) -> Result<bool> {
        match self.status(session) {
            Ok(status) => Ok(status != SessionStatus::Gone),
            Err(error)
                if matches!(session, SessionRef::Pi { .. })
                    && error.downcast_ref::<PiRefusal>().is_some_and(|refusal| {
                        refusal.command == "get_state" && refusal.code == "response_too_large"
                    }) =>
            {
                Ok(true)
            }
            Err(error) => Err(error),
        }
    }
}
