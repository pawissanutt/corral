//! The last transcripts built, kept with exactly what their replay read: a feed write elsewhere
//! (a board row, a host's figures, a topic's status, the clock between the times it shows) or a
//! draft keystroke returns the transcript already built instead of replaying every record.
//!
//! The key lists every input of `replay` (see `replay.rs` and the helpers it calls): the
//! session's UI fields it reads; the detail caches, item continuations and live sessions by
//! revision; the small feed maps it reads by value; the one board fact it reads (the session's
//! file origin); the clock fields; and, for `now`, the instant its words may first change
//! (`model::horizon`). A replay that starts reading another feed field must add it here.
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use corral_protocol::app::AppSession;
use corral_protocol::rows::{AgentRow, AssistantRow};

use crate::model::Id;
use crate::model::daemon::{DetailCache, Feed, Operation};
use crate::model::devices::{DeviceLink, DeviceRow};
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
    details: u64,
    items: u64,
    live: u64,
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
    synced: Option<String>,
}

/// Borrowed form of [`Key`], compared before anything is cloned.
struct Probe<'a> {
    id: &'a Id,
    ui: &'a Ui,
    cache: bool,
    feed: &'a Feed,
    origin: Option<Origin>,
}

impl<'a> Probe<'a> {
    /// None for a cache the feed does not hold, whose contents no revision follows.
    fn new(id: &'a Id, ui: &'a Ui, cache: Option<&DetailCache>, feed: &'a Feed) -> Option<Self> {
        if let Some(cache) = cache {
            let own =
                feed.detail(&corral_protocol::detail::DetailRef::Session { id: id.to_string() });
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
        })
    }

    fn matches(&self, key: &Key) -> bool {
        let (ui, feed) = (self.ui, self.feed);
        key.details == feed.details.revision()
            && key.items == feed.items.revision()
            && key.live == feed.live.revision()
            && key.cache == self.cache
            && &key.id == self.id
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
            && key.synced == feed.synced
    }

    fn worktree(&self) -> Option<&'a std::ffi::OsStr> {
        let row = self.feed.agents.get(self.id.as_str())?;
        Some(row.run.worktree.as_os_str())
    }

    fn key(self) -> Key {
        let (ui, feed) = (self.ui, self.feed);
        Key {
            id: self.id.clone(),
            expanded: ui.expanded.clone(),
            hide_thinking: ui.hide_thinking,
            raw_tools: ui.raw_tools,
            reading: ui.reading.clone(),
            echoes: ui.echoes.clone(),
            cache: self.cache,
            details: feed.details.revision(),
            items: feed.items.revision(),
            live: feed.live.revision(),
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
            synced: feed.synced.clone(),
        }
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
        let found = (entry.transcript.clone(), entry.until);
        kept.insert(0, entry);
        Some(found)
    });
    if let Some((transcript, until)) = hit {
        // The clock a kept build read still bounds whatever includes it.
        if let Some(until) = until {
            crate::model::horizon::note(until);
        }
        return transcript;
    }
    let (transcript, until) = crate::model::horizon::watch(build);
    let transcript = Rc::new(transcript);
    let entry = Kept {
        key: probe.key(),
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
mod tests {
    use super::shared_transcript;
    use crate::model::Id;
    use crate::model::daemon::Feed;
    use crate::model::session::Ui;
    use std::rc::Rc;

    #[test]
    fn a_write_the_replay_does_not_read_keeps_the_build_and_one_it_reads_replays() {
        let id = Id::from("memo-test");
        let mut ui = Ui::default();
        let mut feed = Feed::default();
        let first = shared_transcript(&id, &ui, None, &feed);
        feed.daemon_host_at = Some(7);
        ui.draft = "typing".into();
        assert!(Rc::ptr_eq(
            &first,
            &shared_transcript(&id, &ui, None, &feed)
        ));
        let _ = feed.details.get_mut("absent");
        let second = shared_transcript(&id, &ui, None, &feed);
        assert!(!Rc::ptr_eq(&first, &second), "a detail write replays");
        ui.expanded.insert("call:c1".into());
        assert!(!Rc::ptr_eq(
            &second,
            &shared_transcript(&id, &ui, None, &feed)
        ));
    }
}
