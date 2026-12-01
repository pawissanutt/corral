//! Configuration proposals an assistant prepared in a conversation (`config.change_sets.v1`),
//! reviewed and decided by the owner in one shared sheet. The conversation only names the
//! proposal's ID (`find`); the sheet shows the daemon's own review of it (`config.change_review`)
//! and Apply or Reject send `config.change_decide` for that ID alone. Nothing here touches the
//! Settings editor's draft, and no review content goes into a transcript or a status line.

use std::collections::BTreeMap;

use corral_protocol::config::{
    CONFIG_CHANGE_DECIDE, CONFIG_CHANGE_REVIEW, DecideChangeSet, OwnerDecision, ProposalReview,
    ProposalState, ProposalStatus, ProposalTarget,
};
use serde_json::Value;

use crate::model::Id;
use crate::model::daemon::{Feed, Operation};
use crate::model::effect::Effect;
use crate::model::id::IdSupply;

mod find;
mod review;
#[cfg(test)]
mod tests;

pub use find::{MAX_KNOWN, MAX_SHOWN, found, in_session, is_id, older_available};
pub use review::{Change, Decide, Line, Sheet, SheetBody, Shown, line, sheet};

/// A request about one proposal, under the key its reply is read by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Review { id: String },
    Decide { id: String, decision: OwnerDecision },
}

impl Request {
    pub fn method(&self) -> &'static str {
        match self {
            Request::Review { .. } => CONFIG_CHANGE_REVIEW,
            Request::Decide { .. } => CONFIG_CHANGE_DECIDE,
        }
    }

    pub fn params(&self) -> Value {
        let value = match self {
            Request::Review { id } => serde_json::to_value(ProposalTarget { id: id.clone() }),
            Request::Decide { id, decision } => serde_json::to_value(DecideChangeSet {
                id: id.clone(),
                decision: *decision,
            }),
        };
        value.unwrap_or(Value::Null)
    }
}

/// The reads of one proposal's review: the newest, and the last that answered, which the sheet
/// keeps showing while a fresh read is on its way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reads {
    pub latest: Id,
    pub prior: Option<Id>,
}

/// This device's decision on a proposal: what it sent, under which key, and whether the review
/// was read again once it answered (for the receipt).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub decision: OwnerDecision,
    pub key: Id,
    /// The review read the decision was made on: another decision needs a newer one.
    pub review: Id,
    pub reread: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct State {
    pub ids: IdSupply,
    pub reviews: BTreeMap<String, Reads>,
    pub decisions: BTreeMap<String, Decision>,
    /// The proposal whose review sheet is open.
    pub open: Option<String>,
    /// Each conversation's proposals, newest first, as its transcript named them while this
    /// app ran: one that scrolled out of the loaded transcript (a reconnect reads only its
    /// newest page) stays reopenable from the conversation.
    pub known: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Conversation `session`'s transcript names these proposals, newest first: remember them.
    Seen {
        session: String,
        ids: Vec<String>,
    },
    /// A conversation's dock shows these proposals: read each review not read yet.
    Shown(Vec<String>),
    /// Open the review sheet of a proposal, reading its review afresh.
    Open(String),
    /// Read the open proposal's review again.
    Refresh,
    Close,
    /// Apply or reject proposal `.0`, if it is the open one and its review shows it pending.
    Decide(String, OwnerDecision),
    /// A decision answered: read the review again for its receipt.
    Settled(String),
}

impl State {
    pub fn act(&mut self, action: Action, feed: &Feed) -> Vec<Effect> {
        match action {
            Action::Seen { session, ids } => {
                let known = self.known.entry(session).or_default();
                for id in ids.iter().rev().filter(|id| is_id(id)) {
                    known.retain(|known| known != id);
                    known.insert(0, id.clone());
                }
                known.truncate(MAX_KNOWN);
                Vec::new()
            }
            Action::Shown(ids) => {
                let unread: Vec<String> =
                    ids.into_iter()
                        // A read whose reply the feed no longer holds (a reset sample, an evicted
                        // key) is read again.
                        .filter(|id| {
                            is_id(id)
                                && self.reviews.get(id).is_none_or(|reads| {
                                    !feed.operations.contains_key(&reads.latest)
                                })
                        })
                        .collect();
                unread.into_iter().map(|id| self.read(id)).collect()
            }
            Action::Open(id) if is_id(&id) => {
                self.open = Some(id.clone());
                vec![self.read(id)]
            }
            Action::Open(_) => Vec::new(),
            Action::Refresh => self
                .open
                .clone()
                .map(|id| self.read(id))
                .into_iter()
                .collect(),
            Action::Close => {
                self.open = None;
                Vec::new()
            }
            Action::Decide(id, decision) => {
                if self.open.as_deref() != Some(id.as_str()) {
                    return Vec::new();
                }
                if !matches!(sheet(self, feed).map(|s| s.decide), Some(Decide::Offered)) {
                    return Vec::new();
                }
                let Some(review) = self.reviews.get(&id).map(|reads| reads.latest.clone()) else {
                    return Vec::new();
                };
                let key = self.ids.next_id();
                self.decisions.insert(
                    id.clone(),
                    Decision {
                        decision,
                        key: key.clone(),
                        review,
                        reread: false,
                    },
                );
                vec![Effect::Proposal {
                    key,
                    request: Request::Decide { id, decision },
                }]
            }
            Action::Settled(id) => {
                let Some(decision) = self.decisions.get_mut(&id) else {
                    return Vec::new();
                };
                if decision.reread {
                    return Vec::new();
                }
                decision.reread = true;
                vec![self.read(id)]
            }
        }
    }

    fn read(&mut self, id: String) -> Effect {
        let key = self.ids.next_id();
        let prior = self.reviews.get(&id).map(|reads| reads.latest.clone());
        self.reviews.insert(
            id.clone(),
            Reads {
                latest: key.clone(),
                prior,
            },
        );
        Effect::Proposal {
            key,
            request: Request::Review { id },
        }
    }

    /// The decisions that answered and whose review was not read again yet.
    pub fn unsettled(&self, feed: &Feed) -> Vec<String> {
        self.decisions
            .iter()
            .filter(|(_, decision)| {
                !decision.reread
                    && feed
                        .operations
                        .get(&decision.key)
                        .is_some_and(|op| !op.loading && op.value.is_some())
            })
            .map(|(id, _)| id.clone())
            .collect()
    }
}

/// How a request stands: none while it is on its way.
pub(crate) fn outcome<T: serde::de::DeserializeOwned>(
    feed: &Feed,
    key: &Id,
) -> Option<Result<T, String>> {
    let op: &Operation = feed.operations.get(key).filter(|op| !op.loading)?;
    if let Some(refusal) = &op.refusal {
        return Some(Err(refusal.reason.clone()));
    }
    if let Some(error) = &op.error {
        return Some(Err(error.message.clone()));
    }
    Some(
        op.decode::<T>()
            .ok_or_else(|| "corrald's answer could not be read".to_owned()),
    )
}

/// The newest review that answered: the latest read, else the one before it.
pub(crate) fn review(
    state: &State,
    feed: &Feed,
    id: &str,
) -> Option<Result<ProposalReview, String>> {
    let reads = state.reviews.get(id)?;
    outcome(feed, &reads.latest).or_else(|| {
        reads
            .prior
            .as_ref()
            .and_then(|prior| outcome::<ProposalReview>(feed, prior))
            .filter(Result::is_ok)
    })
}

/// Whether the owner may decide proposal `id` now: its latest review (not an earlier one shown
/// while a read is on its way) says pending, and any earlier decision on this device failed and
/// was followed by a fresh review.
pub(crate) fn decidable(state: &State, feed: &Feed, id: &str) -> bool {
    let Some(reads) = state.reviews.get(id) else {
        return false;
    };
    let pending = matches!(
        outcome::<ProposalReview>(feed, &reads.latest),
        Some(Ok(review)) if review.status.state == ProposalState::Pending
    );
    let free = match state.decisions.get(id) {
        None => true,
        Some(decision) => {
            decision.review != reads.latest
                && matches!(decided(state, feed, id), Some((_, Some(Err(_)))))
        }
    };
    pending && free
}

/// The status a decision answered with, when it did.
pub(crate) fn decided(
    state: &State,
    feed: &Feed,
    id: &str,
) -> Option<(OwnerDecision, Option<Result<ProposalStatus, String>>)> {
    let decision = state.decisions.get(id)?;
    let fresh = state
        .reviews
        .get(id)
        .is_some_and(|reads| reads.latest == decision.review);
    // A reply the client no longer keeps is not still on its way once a newer review was read.
    let result = match feed.operations.get(&decision.key) {
        None if !fresh => Some(Err(
            "this device no longer has the reply; the state above is current".to_owned(),
        )),
        _ => outcome(feed, &decision.key),
    };
    Some((decision.decision, result))
}

/// Words for a proposal state.
pub fn state_word(state: ProposalState) -> &'static str {
    match state {
        ProposalState::Pending => "Waiting for your review",
        ProposalState::Saved => "Saved",
        ProposalState::Rejected => "Rejected",
        ProposalState::Stale => "Stale",
        ProposalState::Expired => "Expired",
    }
}
