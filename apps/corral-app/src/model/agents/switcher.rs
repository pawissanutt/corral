//! The Agents switcher: the assistant's conversations (its chats and the build sessions), the
//! ones pinned on this device first in the order they were pinned, then the rest by their newest
//! activity; the conversation last opened here is selected, so Enter opens it again. New
//! assistant is an entry of its own: it starts a new chat and keys Ask to it, and the chat Ask
//! was on stays listed and readable; nothing is ended. Pins and the last opened conversation
//! are kept per authenticated enrollment and daemon store (`corral.agents.v2`), each by its exact `A-n` or `B-…`: never `quick`,
//! which moves to the next chat once the current one ends.

use std::collections::BTreeMap;

use corral_protocol::rows::{AssistantKind, AssistantRow, AssistantState};
use serde::{Deserialize, Serialize};

use super::{live, session_line};
use crate::model::daemon::Feed;
use crate::model::status::SessionState;
use crate::model::{Id, assistant};

/// The switcher's chord on every form, as the trigger and the palette name it.
pub const AGENTS_KEY: &str = "Ctrl G";
/// The same chord as a terminal's key line writes it.
pub const AGENTS_CHORD: &str = "^G";
pub const AGENTS_LABEL: &str = "Agents";
pub const NEW_ASSISTANT: &str = "New assistant";
pub const NEW_ASSISTANT_NOTE: &str = "a new chat for Ask; the one it was on stays here";
pub const SWITCHER_SUB: &str = "Filter by name, ID or project. Enter opens; P pins or unpins.";
/// The same where the side pane is: S opens the focused conversation there.
pub const SWITCHER_SUB_PANE: &str =
    "Filter by name, ID or project. Enter opens; S side pane; P pins.";
pub const SWITCHER_EMPTY: &str = "No assistant conversations yet.";
pub const PINNED: &str = "Pinned";
pub const RECENT_HEADING: &str = "Recent";
/// Pins kept per store, so the saved preference stays small.
const MOST_PINS: usize = 24;

/// One daemon store's pins and the conversation last opened from this device.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct StoreAgents {
    #[serde(default)]
    pub pinned: Vec<String>,
    #[serde(default)]
    pub last: Option<String>,
    #[serde(default)]
    pub docked: Vec<String>,
    #[serde(default)]
    pub visible_dock: Option<String>,
    /// The side pane's session tabs are kept but not shown; showing a session there clears it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pane_hidden: bool,
}

/// Pins keyed by an unambiguous authenticated enrollment and store pair.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Pins(BTreeMap<String, StoreAgents>);

impl Pins {
    pub fn parse(value: &str) -> Option<Self> {
        serde_json::from_str(value).ok()
    }
    pub fn encode(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }
    pub fn get(&self, store: &str) -> Option<&StoreAgents> {
        self.0.get(store)
    }
    pub(crate) fn store_mut(&mut self, store: &str) -> &mut StoreAgents {
        self.0.entry(store.to_owned()).or_default()
    }
    pub fn pinned(&self, store: &str, id: &str) -> bool {
        self.get(store)
            .is_some_and(|saved| saved.pinned.iter().any(|pin| pin == id))
    }
    /// Pins `id` at the end of the store's pins, or unpins it; whether it is pinned now. Past
    /// the bound the oldest pin gives way.
    pub fn toggle(&mut self, store: &str, id: &str) -> bool {
        let saved = self.0.entry(store.to_owned()).or_default();
        if let Some(at) = saved.pinned.iter().position(|pin| pin == id) {
            saved.pinned.remove(at);
            return false;
        }
        saved.pinned.push(id.to_owned());
        if saved.pinned.len() > MOST_PINS {
            saved.pinned.remove(0);
        }
        true
    }
    /// Remembers `id` as the conversation last opened; whether that changed anything.
    pub fn used(&mut self, store: &str, id: &str) -> bool {
        let saved = self.0.entry(store.to_owned()).or_default();
        if saved.last.as_deref() == Some(id) {
            return false;
        }
        saved.last = Some(id.to_owned());
        true
    }
}

/// The exact conversation `id` names: `quick` as the chat it resolves to now, an `A-n` or a
/// `B-…` the daemon lists as itself; none for anything else (a task's run, `quick` with no
/// current chat).
pub fn exact(feed: &Feed, id: &str) -> Option<String> {
    if id == assistant::QUICK {
        return assistant::quick_id(feed);
    }
    feed.assistants.contains_key(id).then(|| id.to_owned())
}

/// Classification of an assistant-backed conversation in the switcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionKind {
    Build,
    Code,
    Chat,
}

impl SessionKind {
    pub const ALL: [Self; 3] = [Self::Build, Self::Code, Self::Chat];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Build => "build",
            Self::Code => "code",
            Self::Chat => "chat",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Build => "Build",
            Self::Code => "Code",
            Self::Chat => "Chat",
        }
    }
}

/// Filter pill selection inside the switcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KindFilter {
    #[default]
    All,
    Build,
    Code,
    Chat,
}

impl KindFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::Build, Self::Code, Self::Chat];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Build => "build",
            Self::Code => "code",
            Self::Chat => "chat",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Build => "Build",
            Self::Code => "Code",
            Self::Chat => "Chat",
        }
    }

    pub const fn matches(self, kind: SessionKind) -> bool {
        matches!(
            (self, kind),
            (Self::All, _)
                | (Self::Build, SessionKind::Build)
                | (Self::Code, SessionKind::Code)
                | (Self::Chat, SessionKind::Chat)
        )
    }
}

/// One conversation in the switcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: Id,
    /// The chat's title or the build's name; its id when the host named neither.
    pub title: String,
    /// `chat · Idle`, `build · Working`, `chat · Gone · ended`.
    pub note: String,
    pub kind: SessionKind,
    pub state: SessionState,
    pub project: Option<String>,
    /// Current activity or question preview reported by the session.
    pub doing: Option<String>,
    /// Relative age since newest activity (`2m`), when known.
    pub age: Option<String>,
    pub ended: bool,
    pub pinned: bool,
    /// The chat Ask sends to now.
    pub ask: bool,
    /// A chat or a build: what keys Ask when chosen (a chat that has not ended) and what only
    /// opens its page.
    pub keys_ask: bool,
}

impl Entry {
    /// Whether the session's host is no longer running.
    pub fn is_gone(&self) -> bool {
        self.state == SessionState::Gone || self.ended
    }

    /// Multi-token case-insensitive match over id, title, kind, state, project and activity.
    pub fn matches_query(&self, query: &str) -> bool {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return true;
        }
        let haystack_id = self.id.as_str().to_ascii_lowercase();
        let haystack_title = self.title.to_ascii_lowercase();
        let haystack_kind = self.kind.slug();
        let haystack_state = self.state.word().to_ascii_lowercase();
        let haystack_project = self.project.as_deref().unwrap_or("").to_ascii_lowercase();
        let haystack_doing = self.doing.as_deref().unwrap_or("").to_ascii_lowercase();
        trimmed.split_ascii_whitespace().all(|token| {
            let needle = token.to_ascii_lowercase();
            haystack_id.contains(&needle)
                || haystack_title.contains(&needle)
                || haystack_kind.contains(&needle)
                || haystack_state.contains(&needle)
                || haystack_project.contains(&needle)
                || haystack_doing.contains(&needle)
                || (self.ask && "ask".contains(&needle))
                || (self.pinned && "pinned".contains(&needle))
                || (self.ended && "ended".contains(&needle))
        })
    }
}

/// One grouped section inside the filtered switcher view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitcherGroup<'a> {
    pub key: &'static str,
    pub label: &'static str,
    pub show_kind: bool,
    pub entries: Vec<&'a Entry>,
}

/// Filtered, kind-grouped view over [`Switcher`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilteredView<'a> {
    /// Counts matching the text query across `[All, Build, Code, Chat]`.
    pub counts: [usize; 4],
    pub live_groups: Vec<SwitcherGroup<'a>>,
    pub gone: Vec<&'a Entry>,
    pub show_gone: bool,
}

/// The switcher's list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Switcher {
    pub pinned: Vec<Entry>,
    pub recent: Vec<Entry>,
    /// The entry focused as it opens: the conversation last opened here, else the first.
    pub selected: Option<Id>,
}

impl Switcher {
    /// Every entry in the order the switcher lists them.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.pinned.iter().chain(&self.recent)
    }

    /// Groups matching entries into `Pinned`, then live `Build`, `Code`, `Chat`, and folds
    /// unpinned `Gone` sessions unless toggled open, searching, or narrowed to an all-gone kind.
    pub fn view(&self, filter: KindFilter, query: &str, gone_expanded: bool) -> FilteredView<'_> {
        let mut counts = [0usize; 4];
        for entry in self.entries() {
            if entry.matches_query(query) {
                counts[0] += 1;
                match entry.kind {
                    SessionKind::Build => counts[1] += 1,
                    SessionKind::Code => counts[2] += 1,
                    SessionKind::Chat => counts[3] += 1,
                }
            }
        }
        let mut live_groups = Vec::new();
        let pinned: Vec<&Entry> = self
            .pinned
            .iter()
            .filter(|entry| entry.matches_query(query) && filter.matches(entry.kind))
            .collect();
        if !pinned.is_empty() {
            live_groups.push(SwitcherGroup {
                key: "pinned",
                label: PINNED,
                show_kind: true,
                entries: pinned,
            });
        }
        let mut live_by_kind: [Vec<&Entry>; 3] = [Vec::new(), Vec::new(), Vec::new()];
        let mut gone = Vec::new();
        for entry in &self.recent {
            if !entry.matches_query(query) || !filter.matches(entry.kind) {
                continue;
            }
            if entry.is_gone() {
                gone.push(entry);
            } else {
                let slot = match entry.kind {
                    SessionKind::Build => 0,
                    SessionKind::Code => 1,
                    SessionKind::Chat => 2,
                };
                live_by_kind[slot].push(entry);
            }
        }
        for (kind, entries) in SessionKind::ALL.into_iter().zip(live_by_kind) {
            if !entries.is_empty() {
                live_groups.push(SwitcherGroup {
                    key: kind.slug(),
                    label: kind.label(),
                    show_kind: false,
                    entries,
                });
            }
        }
        let show_gone = !gone.is_empty()
            && (gone_expanded
                || !query.trim().is_empty()
                || (filter != KindFilter::All && live_groups.is_empty()));
        FilteredView {
            counts,
            live_groups,
            gone,
            show_gone,
        }
    }
}

/// Whether choosing the conversation keys Ask to it: a chat that has not ended. A build only
/// opens its page.
pub fn keys_ask(row: &AssistantRow) -> bool {
    matches!(row.kind, AssistantKind::Quick | AssistantKind::Session)
        && row.state != AssistantState::Ended
}

fn entry(feed: &Feed, row: &AssistantRow, pinned: bool, ask: Option<&str>) -> Entry {
    let line = session_line(feed, &row.id);
    let title = line
        .as_ref()
        .map(|line| line.name.clone())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| row.id.clone());
    let kind = if super::is_code(row) {
        SessionKind::Code
    } else if row.kind == AssistantKind::Build {
        SessionKind::Build
    } else {
        SessionKind::Chat
    };
    let state = line.as_ref().map_or(SessionState::Gone, |line| line.state);
    let project = line
        .as_ref()
        .and_then(|line| line.project.clone())
        .or_else(|| row.build.as_ref().and_then(|build| build.project.clone()))
        .filter(|project| !project.is_empty());
    let doing = line
        .as_ref()
        .and_then(|line| line.doing.clone())
        .filter(|doing| !doing.is_empty());
    let ts = activity(row);
    let age = (feed.now > 0 && ts > 0).then(|| crate::model::daemon::age(Some(ts), feed.now));
    let ended = row.state == AssistantState::Ended;
    let ask = ask == Some(row.id.as_str());
    let note = [
        Some(kind.slug()),
        line.as_ref().map(|line| line.state.word()),
    ]
    .into_iter()
    .flatten()
    .chain(ended.then_some("ended"))
    .chain(ask.then_some("Ask's chat"))
    .collect::<Vec<_>>()
    .join(" · ");
    Entry {
        id: Id::from(row.id.as_str()),
        title,
        note,
        kind,
        state,
        project,
        doing,
        age,
        ended,
        pinned,
        ask,
        keys_ask: keys_ask(row),
    }
}

/// Unix seconds of the conversation's newest activity, as the host reports it.
fn activity(row: &AssistantRow) -> u64 {
    row.updated
        .as_deref()
        .or(row.created.as_deref())
        .and_then(live::unix)
        .unwrap_or(0)
}

fn number(id: &str) -> u64 {
    id.rsplit('-')
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// The switcher for the store's saved pins: the pinned conversations the daemon lists, in pin
/// order (a pin it does not list now is kept, not shown), then all others newest first. `ask` is the session Ask is keyed to (`quick` or a chat).
pub fn switcher(feed: &Feed, saved: Option<&StoreAgents>, ask: &str) -> Switcher {
    let ask = exact(feed, ask);
    let pins: &[String] = saved.map_or(&[], |saved| &saved.pinned);
    let pinned: Vec<Entry> = pins
        .iter()
        .filter_map(|id| feed.assistants.get(id.as_str()))
        .map(|row| entry(feed, row, true, ask.as_deref()))
        .collect();
    // Each row's state once, not once per comparison.
    let mut others: Vec<(SessionState, &AssistantRow)> = feed
        .assistants
        .values()
        .filter(|row| !pins.contains(&row.id))
        .map(|row| {
            let state = session_line(feed, &row.id).map_or(SessionState::Gone, |line| line.state);
            (state, row)
        })
        .collect();
    others.sort_by(|(a_state, a), (b_state, b)| {
        a_state
            .cmp(b_state)
            .then_with(|| activity(b).cmp(&activity(a)))
            .then_with(|| number(&b.id).cmp(&number(&a.id)))
            .then_with(|| a.id.cmp(&b.id))
    });
    let recent: Vec<Entry> = others
        .into_iter()
        .map(|(_, row)| entry(feed, row, false, ask.as_deref()))
        .collect();
    let mut shown = Switcher {
        pinned,
        recent,
        selected: None,
    };
    let last = saved.and_then(|saved| saved.last.as_deref());
    let selected = shown
        .entries()
        .find(|entry| Some(entry.id.as_str()) == last)
        .or_else(|| shown.entries().next())
        .map(|entry| entry.id.clone());
    shown.selected = selected;
    shown
}

#[cfg(test)]
mod tests {
    use super::super::source_tests::assistant as row;
    use super::*;

    fn feed(rows: &[(&str, AssistantKind, &str)]) -> Feed {
        let mut feed = Feed::default();
        for (id, kind, updated) in rows {
            let mut chat = row(id, *kind);
            chat.updated = Some((*updated).into());
            feed.assistants.insert((*id).into(), chat);
        }
        feed
    }

    /// A pin saved as `quick` would follow Ask to the next chat once the pinned one ended, so a
    /// pin names the chat `quick` resolves to; pins lead in pin order, the rest newest first,
    /// and the conversation last opened here is the one Enter opens.
    #[test]
    fn pins_lead_by_exact_id_and_the_last_opened_is_selected() {
        let feed = feed(&[
            ("A-1", AssistantKind::Quick, "2026-11-20T10:00:00Z"),
            ("A-2", AssistantKind::Session, "2026-11-21T09:00:00Z"),
            ("B-k3x9", AssistantKind::Build, "2026-11-21T10:00:00Z"),
        ]);
        let mut pins = Pins::default();
        let quick = exact(&feed, assistant::QUICK).unwrap_or_default();
        assert_eq!(quick, "A-1");
        assert!(pins.toggle("/s", &quick));
        assert!(pins.used("/s", "A-2"));
        assert!(!pins.used("/s", "A-2"));
        let shown = switcher(&feed, pins.get("/s"), assistant::QUICK);
        let order: Vec<_> = shown.entries().map(|entry| entry.id.to_string()).collect();
        assert_eq!(order, ["A-1", "B-k3x9", "A-2"]);
        assert_eq!(shown.selected.as_ref().map(Id::as_str), Some("A-2"));
        assert!(shown.pinned[0].ask && !shown.recent[0].keys_ask);
        let reread = Pins::parse(&pins.encode().unwrap_or_default()).unwrap_or_default();
        assert_eq!(reread, pins);
        assert!(
            switcher(&feed, reread.get("/other"), assistant::QUICK)
                .pinned
                .is_empty()
        );
    }

    #[test]
    fn groups_by_kind_prioritizes_blocked_and_folds_gone_until_searched_or_filtered() {
        let mut feed = Feed {
            now: 2_000_000_000,
            ..Feed::default()
        };
        let mut build = row("B-live", AssistantKind::Build);
        build.updated = Some("2026-11-21T09:00:00Z".into());
        build.state = AssistantState::Waiting;
        feed.assistants.insert("B-live".into(), build);

        let mut code = row("B-code", AssistantKind::Build);
        code.updated = Some("2026-11-21T08:00:00Z".into());
        code.state = AssistantState::Ended;
        code.build = Some(corral_protocol::rows::BuildFacts {
            harness: None,
            mode: corral_protocol::build::BuildMode::Code,
            name: "B-code".into(),
            project: Some("corral".into()),
            worktree: "/repo".into(),
            repo_root: "/repo".into(),
            branch: None,
            base: None,
            here: true,
            exit: None,
            children: corral_protocol::session_state::Counts::default(),
            diff: None,
        });
        feed.assistants.insert("B-code".into(), code);

        let mut chat = row("A-chat", AssistantKind::Session);
        chat.updated = Some("2026-11-21T10:00:00Z".into());
        feed.assistants.insert("A-chat".into(), chat);

        let mut gone_chat = row("A-old", AssistantKind::Session);
        gone_chat.state = AssistantState::Ended;
        gone_chat.updated = Some("2026-11-21T11:00:00Z".into());
        feed.assistants.insert("A-old".into(), gone_chat);

        let shown = switcher(&feed, None, assistant::QUICK);
        let all = shown.view(KindFilter::All, "", false);
        assert_eq!(all.counts, [4, 1, 1, 2]);
        let group_keys: Vec<_> = all.live_groups.iter().map(|g| g.key).collect();
        assert_eq!(group_keys, ["build", "chat"]);
        assert_eq!(all.gone.len(), 2);
        assert!(!all.show_gone);

        // Searching matches across Gone rows and expands Gone automatically.
        let searched = shown.view(KindFilter::All, "A-old ended", false);
        assert_eq!(searched.counts, [1, 0, 0, 1]);
        assert!(searched.live_groups.is_empty());
        assert_eq!(searched.gone.len(), 1);
        assert!(searched.show_gone);

        // Filtering to Code auto-expands when Code has only Gone sessions.
        let code_view = shown.view(KindFilter::Code, "", false);
        assert!(code_view.live_groups.is_empty());
        assert_eq!(code_view.gone.len(), 1);
        assert!(code_view.show_gone);
    }
}
