use super::shared_transcript;
use crate::model::Id;
use crate::model::daemon::{DetailCache, Feed, detail_key};
use crate::model::session::Ui;
use corral_protocol::detail::DetailRef;
use std::rc::Rc;

fn cache(id: &str) -> (String, DetailCache) {
    let target = DetailRef::Session { id: id.into() };
    let cache = DetailCache {
        transcript_seams: Default::default(),
        target: target.clone(),
        pages: Vec::new(),
        loading: false,
        stale: false,
        error: None,
        merged: None,
    };
    (detail_key(&target), cache)
}

/// Two watched sessions: `a` is shown, `b` streams.
fn feed() -> Feed {
    let mut feed = Feed::default();
    for id in ["a", "b"] {
        let (key, cache) = cache(id);
        feed.details.insert(key, cache);
        feed.live.insert(Id::from(id), Default::default());
    }
    feed.synced = Some("12:00".into());
    feed
}

fn build(feed: &Feed, ui: &Ui) -> Rc<super::Transcript> {
    let id = Id::from("a");
    let cache = feed.detail(&DetailRef::Session { id: "a".into() });
    shared_transcript(&id, ui, cache, feed)
}

#[test]
fn writes_the_replay_does_not_read_keep_the_build() {
    let mut ui = Ui::default();
    let mut feed = feed();
    let first = build(&feed, &ui);
    feed.daemon_host_at = Some(7);
    ui.draft = "typing".into();
    // A Tasks batch advances the sync time; a fresh transcript shows none.
    feed.synced = Some("12:01".into());
    // The other session's stream writes its own detail, live state and continuations.
    let (b, _) = cache("b");
    feed.details.get_mut(&b).unwrap().loading = true;
    feed.live.entry(Id::from("b")).or_default();
    feed.items.insert(
        "b-token".into(),
        crate::model::session::transcript::ItemFetch::Loading,
    );
    assert!(Rc::ptr_eq(&first, &build(&feed, &ui)));
}

#[test]
fn writes_the_replay_reads_build_again() {
    let mut ui = Ui::default();
    let mut feed = feed();
    let (a, _) = cache("a");
    let mut last = build(&feed, &ui);
    let mut changed = |feed: &Feed, ui: &Ui, why: &str| {
        let next = build(feed, ui);
        assert!(!Rc::ptr_eq(&last, &next), "{why} builds again");
        last = next;
    };
    feed.live.entry(Id::from("a")).or_default();
    changed(&feed, &ui, "its live state");
    feed.details.get_mut(&a).unwrap().stale = true;
    changed(&feed, &ui, "its detail");
    feed.synced = Some("12:02".into());
    changed(&feed, &ui, "the sync time its stale notice shows");
    ui.expanded.insert("call:c1".into());
    changed(&feed, &ui, "a disclosure");
    feed.live.remove("a");
    changed(&feed, &ui, "its live state ending");
}
