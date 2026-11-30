//! Activity › Inbox: what someone explicitly brought to the owner's attention (a handoff) or
//! the engine's own required action (a question: a task's block), and the outcome that stays
//! findable once the live item is gone. Read only from the `inbox` detail
//! (`DetailRef::Inbox`), narrowed by the one project scope and the search field's words.
//!
//! Reading is not resolving: selecting an unread item sends `InboxRead` once, and Mark unread
//! sends it back. A handoff in To review is acknowledged (`InboxAcknowledge`); a question never
//! is: it is answered through its task's own operations, the decision band the Tasks inspector
//! shows. A document placement is nonblocking: Accept, Redirect or Dismiss (`placement`).
//! History is read-only.

use corral_protocol::detail::{DetailBody, DetailRef};
use corral_types::Op;
use corral_types::inbox::{InboxItem, InboxKind, InboxResolution};

use crate::model::act::Act;
use crate::model::daemon::Feed;
use crate::model::id::IdSupply;
use crate::model::projects::Scope;
use crate::model::work::{age, when_at};
use crate::model::{Effect, Hue};

pub mod placement;

pub const TITLE: &str = "Inbox";
pub const TO_REVIEW: &str = "To review";
pub const HISTORY: &str = "History";
/// The view switch (`seg-inbox-0`, `seg-inbox-1`): To review, then History.
pub const VIEWS: [(bool, &str); 2] = [(false, TO_REVIEW), (true, HISTORY)];
pub const FILTER_LABEL: &str = "Search the Inbox";
pub const REFRESH: &str = "Refresh";
pub const LOADING: &str = "Reading the Inbox from corrald…";
pub const UNAVAILABLE_HEADING: &str = "The Inbox is unavailable";
pub const STALE: &str = "Shown as last read; reading the Inbox again failed:";
pub const HINT: &str = "Select an item to read it. Reading it never resolves it.";
pub const UNREAD: &str = "Unread";
pub const MARK_UNREAD: &str = "Mark unread";
pub const ACKNOWLEDGE: &str = "Acknowledge";
pub const OPEN_TASK: &str = "Open task";
pub const ANSWER: &str = "Answer on the task page";
pub const ANSWER_CARD: &str = "Answer on its card";
/// Under a question a host's card holds.
pub const CARD_NOTE: &str = "The worker's own card holds this question and its details; answer it there. A reply or acknowledging cannot satisfy it.";
pub const SUMMARY: &str = "Summary";
pub const ARTIFACTS: &str = "Artifacts";
pub const OUTCOME: &str = "Outcome";
/// Under a question in To review: why it has no acknowledge.
pub const QUESTION_NOTE: &str =
    "A question is a required action: answer it through its task. Acknowledging cannot satisfy it.";
pub const HISTORY_NOTE: &str = "Resolved items are kept as a record and cannot be changed here.";

/// The page's own state: the view, the search words and the item selected.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct State {
    pub history: bool,
    pub query: String,
    pub selected: Option<String>,
    pub ids: IdSupply,
    /// A placement's Redirect, open for one item.
    pub redirect: Option<placement::Redirect>,
    /// A placement decision on its way.
    pub sent: Option<placement::Sent>,
    /// The item whose last decision corrald refused: it stays open, to decide again.
    pub refused: Option<String>,
}

impl State {
    pub fn new(ids: IdSupply) -> State {
        State {
            ids,
            ..State::default()
        }
    }

    /// To review or History; the selection stays only if the other view lists it.
    pub fn view(&mut self, history: bool) {
        if self.history != history {
            self.history = history;
            self.selected = None;
            self.redirect = None;
        }
    }

    pub fn search(&mut self, words: &str) {
        self.query = words.to_owned();
    }

    /// The detail this view reads in `scope` (already resolved against the feed).
    pub fn target(&self, scope: &Scope) -> DetailRef {
        let words = self.query.split_whitespace().collect::<Vec<_>>().join(" ");
        DetailRef::Inbox {
            history: self.history,
            project: match scope {
                Scope::All => None,
                Scope::Project(id) => Some(id.to_string()),
            },
            filter: (!words.is_empty()).then_some(words),
        }
    }

    /// Selects item `id` of the shown view; an unread item is marked read unless a read of
    /// it is already on its way (`pending`). A read that failed is sent again next time.
    pub fn select(&mut self, feed: &Feed, scope: &Scope, id: &str, pending: bool) -> Vec<Effect> {
        self.selected = Some(id.to_owned());
        if self
            .redirect
            .as_ref()
            .is_some_and(|redirect| redirect.item != id)
        {
            self.redirect = None;
        }
        let unread = items(feed, &self.target(scope))
            .iter()
            .any(|item| item.id == id && item.read.is_none());
        if !unread || pending {
            return Vec::new();
        }
        self.send(Op::InboxRead {
            id: id.to_owned(),
            read: true,
        })
    }

    /// Mark unread: the item is marked read again only when it is selected again.
    pub fn unread(&mut self, id: &str) -> Vec<Effect> {
        self.send(Op::InboxRead {
            id: id.to_owned(),
            read: false,
        })
    }

    /// Acknowledge a handoff. The engine refuses a question with the task's next steps.
    pub fn acknowledge(&mut self, id: &str) -> Vec<Effect> {
        self.send(Op::InboxAcknowledge { id: id.to_owned() })
    }

    fn send(&mut self, op: Op) -> Vec<Effect> {
        vec![Effect::Act(Act::new(&mut self.ids, op, false))]
    }
}

/// The served rows of `target`, as corrald ordered them.
fn items<'a>(feed: &'a Feed, target: &DetailRef) -> &'a [InboxItem] {
    match feed.detail(target).and_then(|cache| cache.body()) {
        Some(DetailBody::Inbox(page)) => &page.rows,
        _ => &[],
    }
}

/// How many items in scope are unread, from the projects' counts; none when no project
/// reports one.
pub fn unread_count(feed: &Feed, scope: &Scope) -> u64 {
    feed.projects
        .iter()
        .filter(|(id, _)| match scope {
            Scope::All => true,
            Scope::Project(project) => *id == project,
        })
        .filter_map(|(_, row)| row.inbox.map(|count| count.unread))
        .sum()
}

/// Where the read stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Loading,
    Ready,
    Empty(&'static str, String),
    Unavailable(String),
    Stale(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub test_id: String,
    pub kind: &'static str,
    pub hue: Hue,
    pub unread: bool,
    pub title: String,
    /// `corral · T-12`: where it belongs.
    pub place: String,
    pub age: String,
    /// History: the outcome and when.
    pub outcome: Option<String>,
    pub label: String,
}

/// What the inspector offers for the item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// A handoff in To review.
    Acknowledge,
    /// A question in To review: its task's decision band and page; no acknowledge.
    ThroughTask(String),
    /// A question a session host holds as a live card: answered only on that card, where Needs
    /// Me answers it too, never by acknowledging or an ordinary reply.
    OnCard { session: String, card: String },
    /// A document placement in To review: Accept, Redirect or Dismiss; never required.
    Placement,
    /// History, or a question without a task: nothing to do here.
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inspector {
    pub id: String,
    pub title: String,
    pub kind: &'static str,
    pub hue: Hue,
    pub unread: bool,
    pub facts: Vec<(&'static str, String)>,
    pub summary: Option<String>,
    pub artifacts: Vec<String>,
    pub task: Option<String>,
    pub outcome: Option<String>,
    pub note: Option<String>,
    pub answer: Answer,
    pub placement: Option<placement::Proposal>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub target: DetailRef,
    pub history: bool,
    pub status: Status,
    pub rows: Vec<Row>,
    pub inspector: Option<Inspector>,
}

pub fn kind_word(kind: InboxKind) -> &'static str {
    match kind {
        InboxKind::Handoff => "Handoff",
        InboxKind::Question => "Question",
        InboxKind::DocumentPlacement => placement::KIND,
        InboxKind::Other => "Item",
    }
}

fn kind_hue(kind: InboxKind) -> Hue {
    match kind {
        InboxKind::Question => Hue::You,
        InboxKind::Handoff | InboxKind::DocumentPlacement => Hue::Worker,
        InboxKind::Other => Hue::Neutral,
    }
}

pub fn resolution_word(resolution: InboxResolution) -> &'static str {
    match resolution {
        InboxResolution::Acknowledged => "Acknowledged",
        InboxResolution::Answered => "Answered",
        InboxResolution::Resumed => "Answered in the session",
        InboxResolution::Retried => "Retried",
        InboxResolution::Stopped => "Stopped",
        InboxResolution::Dropped => "Dropped",
        InboxResolution::Cleared => "Cleared",
        InboxResolution::Superseded => "Superseded by a newer block",
        InboxResolution::Accepted => "Accepted",
        InboxResolution::Redirected => "Redirected",
        InboxResolution::Dismissed => "Dismissed",
        InboxResolution::Other => "Resolved",
    }
}

fn actor_word(actor: corral_types::Actor) -> &'static str {
    use corral_types::Actor;
    match actor {
        Actor::Owner => "you",
        Actor::Agent => "an agent",
        Actor::Reviewer => "a reviewer",
        Actor::Assistant => "the assistant",
        Actor::Auto => "Corral",
        Actor::Extension => "an extension",
    }
}

fn seconds(at: jiff::Timestamp) -> Option<u64> {
    u64::try_from(at.as_second()).ok()
}

fn outcome_line(item: &InboxItem, feed: &Feed) -> Option<String> {
    let outcome = item.outcome.as_ref()?;
    Some(format!(
        "{} · {}",
        resolution_word(outcome.resolution),
        when_at(outcome.at, feed)
    ))
}

fn row(item: &InboxItem, feed: &Feed) -> Row {
    let kind = kind_word(item.kind);
    let place = [item.project.as_deref(), item.task.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    let unread = item.read.is_none();
    let outcome = outcome_line(item, feed);
    let label = format!(
        "{}{kind}: {}{}",
        if unread { "Unread " } else { "" },
        item.title,
        outcome
            .as_deref()
            .map(|line| format!(", {line}"))
            .unwrap_or_default()
    );
    Row {
        id: item.id.clone(),
        test_id: format!("inbox-{}", item.id),
        kind,
        hue: kind_hue(item.kind),
        unread,
        title: item.title.clone(),
        place,
        age: age(seconds(item.created), feed.now),
        outcome,
        label,
    }
}

/// The inspector's offer for `item`: a question is never acknowledged.
pub fn answer(item: &InboxItem) -> Answer {
    if !item.open() {
        return Answer::None;
    }
    if let Some(card) = &item.card {
        return Answer::OnCard {
            session: card.session.clone(),
            card: card.id.clone(),
        };
    }
    match (item.kind, &item.task) {
        (InboxKind::Question, Some(task)) => Answer::ThroughTask(task.clone()),
        (InboxKind::Question, None) => Answer::None,
        (InboxKind::DocumentPlacement, _) => Answer::Placement,
        (InboxKind::Handoff | InboxKind::Other, _) => Answer::Acknowledge,
    }
}

fn inspect(item: &InboxItem, feed: &Feed) -> Inspector {
    let mut facts = vec![("From", actor_word(item.from).to_owned())];
    facts.extend(item.project.clone().map(|project| ("Project", project)));
    facts.extend(item.run.clone().map(|run| ("Run", run)));
    facts.push(("Source", item.source.clone()));
    facts.push(("Brought", when_at(item.created, feed)));
    facts.push((
        "Read",
        item.read
            .map_or_else(|| "not yet".to_owned(), |at| when_at(at, feed)),
    ));
    let outcome = item.outcome.as_ref().map(|outcome| {
        let mut line = format!(
            "{} by {} · {}",
            resolution_word(outcome.resolution),
            actor_word(outcome.by),
            when_at(outcome.at, feed)
        );
        if let Some(seq) = outcome.seq {
            line.push_str(&format!(" · event {seq}"));
        }
        line
    });
    Inspector {
        id: item.id.clone(),
        title: item.title.clone(),
        kind: kind_word(item.kind),
        hue: kind_hue(item.kind),
        unread: item.read.is_none(),
        facts,
        summary: item.summary.clone().filter(|summary| !summary.is_empty()),
        artifacts: item.artifacts.clone(),
        task: item.task.clone(),
        outcome,
        note: item
            .outcome
            .as_ref()
            .and_then(|outcome| outcome.note.clone()),
        answer: answer(item),
        placement: placement::proposal(item),
    }
}

fn empty(history: bool, filtered: bool, scoped: bool) -> Status {
    let (heading, words) = match (history, filtered) {
        (_, true) => ("Nothing matches", "No item matches every word typed."),
        (false, false) => (
            "Nothing to review",
            "Handoffs, questions and document proposals brought to you show here until they are resolved.",
        ),
        (true, false) => (
            "No history yet",
            "Acknowledged handoffs, answered questions and decided proposals are kept here.",
        ),
    };
    let words = if scoped {
        format!("{words} Only this project is in scope.")
    } else {
        words.to_owned()
    };
    Status::Empty(heading, words)
}

/// The page for `state` in `scope` (resolved against the feed).
pub fn page(state: &State, feed: &Feed, scope: &Scope) -> Page {
    let target = state.target(scope);
    let cache = feed.detail(&target);
    let served = cache.and_then(|cache| match cache.body() {
        Some(DetailBody::Inbox(page)) => Some(page),
        _ => None,
    });
    let error = cache.and_then(|cache| cache.error.as_ref().map(|e| e.message.clone()));
    let status = match (served, error) {
        (None, Some(why)) => Status::Unavailable(why),
        (None, None) => Status::Loading,
        (Some(_), Some(why)) => Status::Stale(why),
        (Some(page), None) if page.rows.is_empty() => empty(
            state.history,
            !state.query.trim().is_empty(),
            matches!(scope, Scope::Project(_)),
        ),
        (Some(_), None) => Status::Ready,
    };
    let rows = served.map_or(&[][..], |page| page.rows.as_slice());
    let inspector = state
        .selected
        .as_deref()
        .and_then(|id| rows.iter().find(|item| item.id == id))
        .map(|item| inspect(item, feed));
    Page {
        history: state.history,
        rows: rows.iter().map(|item| row(item, feed)).collect(),
        status,
        inspector,
        target,
    }
}

/// An item's artifact references as the inspector shows them: task artifacts as citations,
/// which are kept resolved and name their title and kind; anything the citation grammar does
/// not read (a project library's `<project>:<n>`) as a reference opened directly, in order.
/// Only a reference that is wholly one citation is one: a library address whose project name
/// holds something citation-shaped (`docs-T-2:3`) is opened as named, never as `T-2:3`.
pub fn artifact_links(refs: &[String]) -> (Vec<crate::model::cite::Cite>, Vec<String>) {
    let mut cites: Vec<crate::model::cite::Cite> = Vec::new();
    let mut direct = Vec::new();
    for reference in refs {
        let whole = crate::model::cite::cites(reference)
            .into_iter()
            .find(|cite| &cite.text == reference);
        match whole {
            Some(cite) if !cites.contains(&cite) => cites.push(cite),
            Some(_) => {}
            None => direct.push(reference.clone()),
        }
    }
    (cites, direct)
}

#[cfg(test)]
mod tests;
