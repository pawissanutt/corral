//! The last transcripts built, kept with exactly what their replay read: a feed write elsewhere
//! (a board row, a host's figures, a topic's status, another session's stream, the clock between
//! the times it shows) or a draft keystroke returns the transcript already built instead of
//! replaying every record.
//!
//! The key lists every input of `replay` (see `replay.rs` and the helpers it calls): the
//! session's UI fields it reads; the detail caches, item continuations and live sessions it
//! read, each by its entry's revision as `model::entries` recorded them during the build; the
//! small feed maps it reads by value; the one board fact it reads (the session's file origin);
//! the clock fields; the last sync time only while the stale notice can show it; and, for `now`,
//! the instant its words may first change (`model::horizon`). A replay that starts reading
//! another feed field must add it here.
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use corral_protocol::app::AppSession;
use corral_protocol::detail::DetailRef;
use corral_protocol::rows::{AgentRow, AssistantRow};

use crate::model::Id;
use crate::model::daemon::{DetailCache, Feed, Operation, detail_key};
use crate::model::devices::{DeviceLink, DeviceRow};
use crate::model::entries::{self, Map, Read};
use crate::model::files::mention::Origin;
use crate::model::session::Ui;
use crate::model::session::echo::Sent;

use super::{Reading, Transcript};

/// Transcripts kept: the Session page, Ask and a docked or child conversation can each hold one.
const KEPT: usize = 6;

#[derive(PartialEq)]
struct Key {
    id: Id,
    expanded: BTreeSet<String>,
    hide_thinking: bool,
    raw_tools: bool,
    reading: Reading,
    echoes: Vec<Sent>,
    /// Whether the feed's own cache for `id` was passed.
    cache: bool,
    /// The detail, item and live entries the build read, with their revisions.
    reads: Vec<Read>,
    capabilities: BTreeSet<String>,
    agents: BTreeMap<Id, AgentRow>,
    assistants: BTreeMap<Id, AssistantRow>,
    operations: BTreeMap<Id, Operation>,
    session: Option<AppSession>,
    device: DeviceLink,
    devices: Vec<DeviceRow>,
    origin: Option<Origin>,
    /// The run's worktree as spelled: `PathBuf` equality ignores `.` components a tool row's
    /// path prefix does not.
    worktree: Option<std::ffi::OsString>,
    date: String,
    clock: String,
    time_zone: Option<jiff::tz::TimeZone>,
    /// The last sync time, only while the passed cache is stale and its notice shows it.
    synced: Option<String>,
}

/// Borrowed form of [`Key`], compared before anything is cloned.
struct Probe<'a> {
    id: &'a Id,
    ui: &'a Ui,
    cache: bool,
    feed: &'a Feed,
    origin: Option<Origin>,
    synced: Option<&'a String>,
}

impl<'a> Probe<'a> {
    /// None for a cache the feed does not hold, whose contents no revision follows.
    fn new(id: &'a Id, ui: &'a Ui, cache: Option<&DetailCache>, feed: &'a Feed) -> Option<Self> {
        if let Some(cache) = cache {
            let own = feed.detail(&DetailRef::Session { id: id.to_string() });
            if !own.is_some_and(|own| std::ptr::eq(own, cache)) {
                return None;
            }
        }
        Some(Self {
            id,
            ui,
            cache: cache.is_some(),
            feed,
            origin: crate::model::files::mention::session_origin(feed, id.as_str()),
            synced: shows_synced(cache)
                .then_some(feed.synced.as_ref())
                .flatten(),
        })
    }

    fn matches(&self, key: &Key) -> bool {
        let (ui, feed) = (self.ui, self.feed);
        key.cache == self.cache
            && &key.id == self.id
            && key
                .reads
                .iter()
                .all(|read| current(feed, read) == read.revision)
            && key.hide_thinking == ui.hide_thinking
            && key.raw_tools == ui.raw_tools
            && key.expanded == ui.expanded
            && key.reading == ui.reading
            && key.echoes == ui.echoes
            && key.capabilities == feed.capabilities
            && key.agents == feed.agents
            && key.assistants == feed.assistants
            && key.operations == feed.operations
            && key.session == feed.session
            && key.device == feed.device
            && key.devices == feed.devices
            && key.origin == self.origin
            && key.worktree.as_deref() == self.worktree()
            && key.date == feed.date
            && key.clock == feed.clock
            && key.time_zone == feed.time_zone
            && key.synced.as_ref() == self.synced
    }

    fn worktree(&self) -> Option<&'a std::ffi::OsStr> {
        let row = self.feed.agents.get(self.id.as_str())?;
        Some(row.run.worktree.as_os_str())
    }

    fn key(self, reads: Vec<Read>) -> Key {
        let (ui, feed) = (self.ui, self.feed);
        Key {
            id: self.id.clone(),
            expanded: ui.expanded.clone(),
            hide_thinking: ui.hide_thinking,
            raw_tools: ui.raw_tools,
            reading: ui.reading.clone(),
            echoes: ui.echoes.clone(),
            cache: self.cache,
            reads,
            capabilities: feed.capabilities.clone(),
            agents: feed.agents.clone(),
            assistants: feed.assistants.clone(),
            operations: feed.operations.clone(),
            session: feed.session.clone(),
            device: feed.device.clone(),
            devices: feed.devices.clone(),
            worktree: self.worktree().map(ToOwned::to_owned),
            origin: self.origin,
            date: feed.date.clone(),
            clock: feed.clock.clone(),
            time_zone: feed.time_zone.clone(),
            synced: self.synced.cloned(),
        }
    }
}

/// Whether `replay`'s stale note names the last sync time: a page shown, no error (a history
/// cap or a failure) to say instead, stale and not loading. The cache's fields are in its
/// entry's revision.
fn shows_synced(cache: Option<&DetailCache>) -> bool {
    super::page(cache).is_some()
        && cache.is_some_and(|cache| cache.stale && !cache.loading && cache.error.is_none())
}

/// The revision `read` would record now.
fn current(feed: &Feed, read: &Read) -> u64 {
    match (read.map, read.key.as_deref()) {
        (Map::Details, Some(key)) => feed.details.revision_of(key),
        (Map::Details, None) => feed.details.revision(),
        (Map::Items, Some(key)) => feed.items.revision_of(key),
        (Map::Items, None) => feed.items.revision(),
        (Map::Live, Some(key)) => feed.live.revision_of(key),
        (Map::Live, None) => feed.live.revision(),
    }
}

struct Kept {
    key: Key,
    /// `now` when it was built, and the first `now` its words may differ at.
    built: u64,
    until: Option<u64>,
    transcript: Rc<Transcript>,
}

thread_local! {
    static KEPT_TRANSCRIPTS: RefCell<Vec<Kept>> = const { RefCell::new(Vec::new()) };
}

/// [`super::transcript`], shared with every view of the same inputs: a feed write it does not
/// read returns the one already built.
pub fn shared_transcript(
    id: &Id,
    ui: &Ui,
    cache: Option<&DetailCache>,
    feed: &Feed,
) -> Rc<Transcript> {
    kept(id, ui, cache, feed, || {
        super::replay::replay(id, ui, cache, feed, false)
    })
}

/// The transcript `build` makes of these inputs: a kept one when nothing it reads changed.
fn kept(
    id: &Id,
    ui: &Ui,
    cache: Option<&DetailCache>,
    feed: &Feed,
    build: impl FnOnce() -> Transcript,
) -> Rc<Transcript> {
    let Some(probe) = Probe::new(id, ui, cache, feed) else {
        return Rc::new(build());
    };
    let now = feed.now;
    let hit = KEPT_TRANSCRIPTS.with(|kept| {
        let mut kept = kept.borrow_mut();
        let at = kept.iter().position(|entry| {
            now >= entry.built
                && entry.until.is_none_or(|until| now < until)
                && probe.matches(&entry.key)
        })?;
        let entry = kept.remove(at);
        // What a kept build read still bounds whatever includes it.
        entries::renote(&entry.key.reads);
        let found = (entry.transcript.clone(), entry.until);
        kept.insert(0, entry);
        Some(found)
    });
    if let Some((transcript, until)) = hit {
        if let Some(until) = until {
            crate::model::horizon::note(until);
        }
        return transcript;
    }
    // The passed cache is the feed's own entry, which replay reads without the map.
    let own = detail_key(&DetailRef::Session { id: id.to_string() });
    let ((transcript, until), reads) = entries::watch(|| {
        let _ = feed.details.get(&own);
        crate::model::horizon::watch(build)
    });
    let transcript = Rc::new(transcript);
    let entry = Kept {
        key: probe.key(reads),
        built: now,
        until,
        transcript: transcript.clone(),
    };
    KEPT_TRANSCRIPTS.with(|kept| {
        let mut kept = kept.borrow_mut();
        kept.insert(0, entry);
        kept.truncate(KEPT);
    });
    transcript
}

#[cfg(test)]
#[path = "memo_tests.rs"]
mod tests;
