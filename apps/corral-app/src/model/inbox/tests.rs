use corral_protocol::detail::{DetailBody, DetailRef, DetailReply, InboxPage};
use corral_types::inbox::{InboxItem, InboxKind};
use corral_types::{Actor, Op};

use super::*;
use crate::model::daemon::{DetailCache, detail_key};

fn item(id: &str, kind: InboxKind, read: bool) -> InboxItem {
    InboxItem {
        placement: None,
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

fn put(feed: &mut Feed, target: DetailRef, body: DetailBody, stale: bool) {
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
            stale,
            error: None,
            merged: Some(body),
        },
    );
}

/// `corral`'s library: folder F-1 holding D-1 at revision `revision`.
fn library(revision: u32) -> corral_types::DocumentTree {
    let at = jiff::Timestamp::UNIX_EPOCH;
    corral_types::DocumentTree {
        project: "corral".into(),
        folders: vec![corral_types::DocumentFolder {
            id: "F-1".into(),
            project: "corral".into(),
            parent: None,
            name: "Routing".into(),
            created: at,
        }],
        documents: vec![corral_types::Document {
            id: "D-1".into(),
            project: "corral".into(),
            folder: Some("F-1".into()),
            title: "Findings".into(),
            doc_type: "report".into(),
            description: None,
            created: at,
            updated: at,
            revision,
            artifact: "T-8:2".into(),
            withheld: false,
        }],
    }
}

fn with_library(feed: &mut Feed, revision: u32, stale: bool) {
    put(
        feed,
        crate::model::documents::tree_target("corral"),
        DetailBody::Documents(library(revision)),
        stale,
    );
}

fn decisions(effects: &[Effect]) -> Vec<corral_types::placement::PlacementDecision> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Act(act) => match &act.op {
                Op::InboxDecidePlacement { decision, .. } => Some(decision.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// A placement is nonblocking and never acknowledged; Redirect sends nothing until confirmed,
/// picks only from a current library (never a stale copy), and sends exactly what was shown.
#[test]
fn a_redirect_sends_only_the_confirmed_reviewed_target() {
    use corral_types::placement::{PlacementDecision, PlacementDestination, PlacementTarget};
    assert_eq!(
        answer(&item("I-7", InboxKind::DocumentPlacement, false)),
        Answer::Placement
    );
    let update = PlacementDestination::Update {
        document: "D-1".into(),
        revision: 3,
    };
    let mut state = State::default();
    let mut feed = Feed::default();
    with_library(&mut feed, 3, true);
    state.redirect_open("I-7", "corral");
    state.redirect_pick(&feed, update.clone());
    assert!(
        state.redirect_confirm().is_empty(),
        "nothing picked from a stale library"
    );
    with_library(&mut feed, 3, false);
    state.redirect_pick(&feed, update.clone());
    assert!(state.sent.is_none(), "picking sends nothing");
    let sent = decisions(&state.redirect_confirm());
    let reviewed = PlacementTarget::from_tree(&library(3), update);
    assert_eq!(
        sent,
        [PlacementDecision::Redirect {
            target: reviewed.unwrap()
        }]
    );
}

/// A refused decision is never sent again by itself, even on a second press of Redirect here:
/// the pick is forgotten and the item stays open, so only a fresh review sends again, here the
/// same document at its newer revision.
#[test]
fn a_refused_redirect_is_not_resent_without_a_fresh_review() {
    use corral_types::placement::{PlacementDecision, PlacementDestination};
    let mut state = State::default();
    let mut feed = Feed::default();
    with_library(&mut feed, 3, false);
    state.redirect_open("I-7", "corral");
    let pick = |revision| PlacementDestination::Update {
        document: "D-1".into(),
        revision,
    };
    state.redirect_pick(&feed, pick(3));
    assert_eq!(decisions(&state.redirect_confirm()).len(), 1);
    assert!(
        state.redirect_confirm().is_empty(),
        "one decision at a time"
    );
    state.settled(false);
    assert_eq!(state.refused.as_deref(), Some("I-7"));
    assert!(
        state.redirect_confirm().is_empty(),
        "a refusal is not retried"
    );
    with_library(&mut feed, 4, false);
    state.redirect_pick(&feed, pick(4));
    let again = decisions(&state.redirect_confirm());
    assert!(
        matches!(&again[..], [PlacementDecision::Redirect { target }]
            if target.destination == pick(4)),
        "{again:?}"
    );
}

/// A handoff may carry a project library artifact (`corral:3`), which the citation grammar does
/// not read: it must still be offered, not dropped with the task artifacts' citation rows, and a
/// project name holding something citation-shaped must not become another task's citation.
#[test]
fn a_library_artifact_is_kept_beside_task_citations() {
    let refs = ["T-2:6", "corral:3", "docs-T-2:3", "T-2:3"].map(str::to_owned);
    let (cites, direct) = artifact_links(&refs);
    let cited: Vec<&str> = cites.iter().map(|cite| cite.text.as_str()).collect();
    assert_eq!(cited, ["T-2:6", "T-2:3"]);
    assert_eq!(direct, ["corral:3", "docs-T-2:3"]);
}
