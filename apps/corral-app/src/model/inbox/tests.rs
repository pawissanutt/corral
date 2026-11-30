use corral_protocol::detail::{DetailBody, DetailReply, InboxPage};
use corral_types::inbox::{InboxItem, InboxKind};
use corral_types::{Actor, Op};

use super::*;
use crate::model::daemon::{DetailCache, detail_key};

fn item(id: &str, kind: InboxKind, read: bool) -> InboxItem {
    InboxItem {
        id: id.into(),
        kind,
        source: format!("{}:1", kind.as_str()),
        project: Some("corral".into()),
        task: Some("T-8".into()),
        run: None,
        title: format!("{id} title"),
        summary: None,
        artifacts: Vec::new(),
        from: Actor::Agent,
        attempt: None,
        created: jiff::Timestamp::UNIX_EPOCH,
        read: read.then_some(jiff::Timestamp::UNIX_EPOCH),
        card: None,
        outcome: None,
    }
}

fn feed(state: &State, rows: Vec<InboxItem>) -> Feed {
    let mut feed = Feed::default();
    let target = state.target(&Scope::All);
    let body = DetailBody::Inbox(InboxPage { rows });
    feed.details.insert(
        detail_key(&target),
        DetailCache {
            transcript_seams: Default::default(),
            target,
            pages: vec![DetailReply {
                etag: String::new(),
                as_of: String::new(),
                seq: 0,
                next: None,
                body: Some(body.clone()),
            }],
            loading: false,
            stale: false,
            error: None,
            merged: Some(body),
        },
    );
    feed
}

fn reads(effects: &[Effect]) -> Vec<(String, bool)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Act(act) => match &act.op {
                Op::InboxRead { id, read } => Some((id.clone(), *read)),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// Selecting an unread item marks it read, not again while that read is on its way, but
/// again once it failed (the row still unread, nothing pending); a read item never does.
#[test]
fn opening_an_unread_item_sends_exactly_one_read() {
    let mut state = State::default();
    let feed = feed(
        &state,
        vec![
            item("I-1", InboxKind::Handoff, false),
            item("I-2", InboxKind::Handoff, true),
        ],
    );
    let first = state.select(&feed, &Scope::All, "I-1", false);
    let again = state.select(&feed, &Scope::All, "I-1", true);
    let retried = state.select(&feed, &Scope::All, "I-1", false);
    let read = state.select(&feed, &Scope::All, "I-2", false);
    assert_eq!(reads(&first), [("I-1".to_owned(), true)]);
    assert_eq!(reads(&retried), [("I-1".to_owned(), true)]);
    assert!(again.is_empty() && read.is_empty());
    assert!(
        first
            .iter()
            .all(|effect| !matches!(effect, Effect::Act(act) if matches!(act.op, Op::InboxAcknowledge { .. }))),
        "reading never acknowledges"
    );
}

/// A question is the task's required action: the inspector must never offer to acknowledge
/// or dismiss it, only its task's answer path.
#[test]
fn a_question_offers_no_acknowledge() {
    let question = item("I-3", InboxKind::Question, false);
    assert_eq!(answer(&question), Answer::ThroughTask("T-8".into()));
    let mut carded = question.clone();
    carded.card = Some(corral_types::inbox::InboxCard {
        session: "T-8_R1".into(),
        id: "q-1".into(),
        approval: true,
    });
    assert_eq!(
        answer(&carded),
        Answer::OnCard {
            session: "T-8_R1".into(),
            card: "q-1".into()
        },
        "a host's question is answered on its own card"
    );
    assert_eq!(
        answer(&item("I-4", InboxKind::Handoff, false)),
        Answer::Acknowledge
    );
}
