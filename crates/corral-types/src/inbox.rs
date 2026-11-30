//! The owner's Inbox: what someone explicitly brought to the owner's attention, and the
//! outcome that stays findable after the live item is gone.
//!
//! An item is a thin index over a canonical source, never a copy of it:
//! - a **handoff** is created explicitly (`corral inbox handoff`) and names its project, an
//!   optional task and canonical artifact references (`T-12:3`); the owner acknowledges it;
//! - a **document placement** proposes an exact artifact and destination without publishing;
//! - a **question** is the engine's own required action: a task's `blocked` event. Its
//!   source is that event's sequence number (`blocked:<seq>`), the same block Needs Me
//!   shows. It is answered only through the task's existing operations (Reply, Retry, …);
//!   reading or acknowledging it never resolves it.
//!
//! Read state is independent of the outcome.
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::{
    Actor,
    placement::{PlacementResult, PlacementTarget},
};

/// At most this many bytes of a title (cut on a character boundary).
pub const INBOX_TITLE_MAX: usize = 200;
/// At most this many bytes of a summary or an outcome note.
pub const INBOX_SUMMARY_MAX: usize = 1000;
/// At most this many artifact references on one handoff.
pub const INBOX_ARTIFACTS_MAX: usize = 16;
/// A handoff's idempotency key: at most this many ASCII letters, digits, `-`, `_` or `.`.
pub const INBOX_KEY_MAX: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxKind {
    /// An explicit, nonblocking handoff; acknowledged by the owner.
    Handoff,
    /// A required owner action (a task's block); answered through the task.
    Question,
    /// An explicit, nonblocking suggestion for Insight › Documents.
    DocumentPlacement,
    #[serde(other)]
    Other,
}

impl InboxKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Handoff => "handoff",
            Self::Question => "question",
            Self::DocumentPlacement => "document_placement",
            Self::Other => "other",
        }
    }
}

/// How an item left To review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxResolution {
    /// The owner acknowledged a handoff.
    Acknowledged,
    /// The owner replied to the task (`Op::Reply`).
    Answered,
    /// The worker's session went on without an engine reply: answered in the session.
    Resumed,
    Retried,
    Stopped,
    Dropped,
    /// The task moved on another way (moved, approved, reopened, …).
    Cleared,
    /// A newer block replaced this one; the newer item carries the open action.
    Superseded,
    Accepted,
    Redirected,
    Dismissed,
    #[serde(other)]
    Other,
}

impl InboxResolution {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Acknowledged => "acknowledged",
            Self::Answered => "answered",
            Self::Resumed => "resumed",
            Self::Retried => "retried",
            Self::Stopped => "stopped",
            Self::Dropped => "dropped",
            Self::Cleared => "cleared",
            Self::Superseded => "superseded",
            Self::Accepted => "accepted",
            Self::Redirected => "redirected",
            Self::Dismissed => "dismissed",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxOutcome {
    pub resolution: InboxResolution,
    pub at: Timestamp,
    pub by: Actor,
    /// The engine event that resolved it, when one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    /// A bounded excerpt of the owner's own reply text; never attachment content, tool
    /// arguments or approval payloads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The destination actually accepted, not the proposed one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<PlacementResult>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxItem {
    /// `I-<n>`, stable for the item's life.
    pub id: String,
    pub kind: InboxKind,
    /// The canonical source action: `blocked:<event seq>` for a question,
    /// `handoff:<key>` for a handoff, or `proposal:<digest>` for a placement.
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Canonical artifact references (`T-12:3`), linked rather than copied.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<String>,
    pub from: Actor,
    pub created: Timestamp,
    /// When the owner read it; unrelated to its outcome.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<InboxOutcome>,
    /// The live card that asks it, when a session host holds the question: it is answered
    /// only on that card (`session.card.answer`), never by an ordinary reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card: Option<InboxCard>,
    /// An answer its host took and is still carrying out (a plan approval `preparing`): the
    /// item stays open until the host reports this attempt failed, which drops it, or the card
    /// leaves without such a failure, which makes it the outcome.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<InboxAttempt>,
    /// The proposed destination as it was seen at submission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<PlacementTarget>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxAttempt {
    /// The host instance and its attempt counter, as its plan-mode state reports them.
    pub host: String,
    pub epoch: String,
    pub by: Actor,
    pub at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A session host's question card: the session (`T-12_R1` for a task's run, `A-3` for a
/// chat, `B-…` for a build) and the card's own ID.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxCard {
    pub session: String,
    pub id: String,
    /// A tool approval: its payload stays on the live card and is never kept here.
    #[serde(default)]
    pub approval: bool,
}

/// What the Inbox keeps of a tool approval in place of its payload.
pub const APPROVAL_SUMMARY: &str =
    "The worker asks to approve a tool call; its details are on the live card.";

impl InboxItem {
    /// Still in To review: no outcome yet.
    pub fn open(&self) -> bool {
        self.outcome.is_none()
    }
}

/// A new explicit handoff.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewHandoff {
    /// Required unless `task` names one with a project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<String>,
    /// A retry with the same key and content returns the first item; different content
    /// under the same key is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

/// Which Inbox list to read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxView {
    /// Items without an outcome, newest first.
    #[default]
    ToReview,
    /// Items with an outcome, most recently resolved first.
    History,
}

/// Cut `text` to at most `max` bytes on a character boundary, trimmed.
pub fn bounded(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", text[..end].trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_cuts_on_a_character_boundary() {
        assert_eq!(bounded("  short ", 10), "short");
        assert_eq!(bounded("ééé", 3), "é…");
    }
}
