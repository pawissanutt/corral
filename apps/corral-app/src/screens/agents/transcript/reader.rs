//! One paging identity and one geometry namespace per mounted scroll surface.

use std::cell::RefCell;
use std::rc::Rc;

use corral_protocol::detail::DetailRef;
use nsh_core::prelude::*;

use crate::model::Id;
use crate::model::daemon::{Feed, ReaderIntent, ReaderPage, ReaderStep};
use crate::model::session::{
    Action,
    transcript::{self, Shared, Transcript},
};
use crate::state::AppState;

use super::{anchors, run};

/// Room left above a revealed message, in points, so its head shows.
const REVEAL_ROOM: f32 = 12.0;

#[derive(Clone)]
pub(crate) struct Reader {
    app: AppState,
    pub(super) scroller: ElementRef,
    pub(super) holder: u64,
    bound: Rc<RefCell<Option<ReaderIntent>>>,
    offset: Rc<RefCell<Option<f32>>>,
    pub(super) back: Signal<u32>,
    /// What the view shows (scroll offset and height), moved in steps of a quarter view so
    /// rows are mounted or retired as the reader nears them, not on every scrolled point.
    pub(super) window: Signal<Option<(f32, f32)>>,
    /// A retired row a reveal asked for, mounted until the next reveal.
    pub(super) pinned: Signal<Option<String>>,
    /// What the owner opened in this view's items, by scope, message and item: rows away from
    /// the reader are unmounted, and the transcript may be drawn again in the same view.
    pub(super) kept: crate::screens::kept::Kept,
}

impl Reader {
    pub(crate) fn new(app: AppState) -> Self {
        let scroller = element_ref();
        let holder = anchors::view(scroller);
        let app = untracked(|| app.scope());
        let bound = Rc::new(RefCell::new(None::<ReaderIntent>));
        let dispose = bound.clone();
        cleanup(move || {
            if let Some(intent) = dispose.take() {
                app.transcript_step(intent);
            }
        });
        Self {
            app,
            scroller,
            holder,
            bound,
            offset: Rc::default(),
            back: signal(0),
            window: signal(None),
            pinned: signal(None),
            kept: Default::default(),
        }
    }

    /// Whether row `anchor`, placed at `extent` (top in the scroll content and height; none
    /// until laid out), is within a view of what the reader sees; a row `drawn` now stays so
    /// for half a view more, so a reflow at the edge does not mount and retire it in turn.
    /// Rows not laid out yet, and every row before the view reports where it is, are mounted.
    pub(super) fn near(&self, anchor: &str, extent: Option<(f32, f32)>, drawn: bool) -> bool {
        if self.pinned.with(|pin| pin.as_deref() == Some(anchor)) {
            return true;
        }
        let (Some((offset, height)), Some((top, high))) = (self.window.get(), extent) else {
            return true;
        };
        let slack = if drawn { height / 2.0 } else { 0.0 };
        top + high >= offset - height - slack && top <= offset + 2.0 * height + slack
    }

    pub(crate) fn geometry(&self, scope: &str) -> String {
        format!("reader:{}:{scope}", self.holder)
    }

    /// Scrolls this view to message `anchor` of `scope` (to its item `key` when placed), as a
    /// reader's own scroll would: the view stops following the end and holds them there. False
    /// while the message is not laid out in this view.
    pub(crate) fn reveal(&self, scope: &str, anchor: &str, key: Option<&str>) -> bool {
        self.reveal_within(scope, anchor, key.map(str::to_owned), 3)
    }

    /// A row retired out of view keeps its place but not its items: it is mounted first, and
    /// the item is looked for again once laid out (`tries` more times).
    fn reveal_within(&self, scope: &str, anchor: &str, key: Option<String>, tries: u8) -> bool {
        let geometry = self.geometry(scope);
        let waiting = key
            .as_deref()
            .is_some_and(|key| !anchors::item_shown(&geometry, anchor, key));
        if waiting && tries > 0 && anchors::top_of(&geometry, anchor, None).is_some() {
            if self
                .pinned
                .with_untracked(|pin| pin.as_deref() != Some(anchor))
            {
                self.pinned.set(Some(anchor.to_owned()));
            }
            let (reader, scope, anchor) = (self.clone(), scope.to_owned(), anchor.to_owned());
            after_answer(move || {
                reader.reveal_within(&scope, &anchor, key, tries - 1);
            });
            return true;
        }
        match anchors::top_of(&geometry, anchor, key.as_deref()) {
            Some(top) => {
                self.scroller
                    .scroll_to_offset(px((top - REVEAL_ROOM).max(0.0)), true);
                true
            }
            None => false,
        }
    }

    fn identity(&self, feed: &Feed, scope: &Id) -> Option<ReaderIntent> {
        let scope = scope.to_string();
        let cache = feed.detail(&DetailRef::Session { id: scope.clone() });
        let resolved = transcript::page(cache)?.id.clone();
        Some(ReaderIntent {
            holder: self.holder,
            store: feed.store.clone(),
            scope,
            resolved,
            anchor: None,
            step: ReaderStep::Close,
        })
    }

    fn page<'a>(&self, feed: &'a Feed, id: &ReaderIntent) -> Option<&'a ReaderPage> {
        let page = feed.transcript_windows.get(&self.holder)?;
        (page.scope == id.scope && transcript::page(Some(&page.cache))?.id == id.resolved)
            .then_some(page)
    }

    pub(crate) fn status(&self, scope: &Id) -> (bool, bool, bool) {
        self.app.feed.with(|feed| {
            let page = self
                .identity(feed, scope)
                .and_then(|id| self.page(feed, &id));
            page.map_or((false, false, false), |p| (true, p.newer, p.cache.loading))
        })
    }

    pub(super) fn scrolled(&self, offset: f32, height: f32) {
        self.offset.replace(Some(offset));
        let moved = self.window.with_untracked(|window| {
            window.is_none_or(|(was, high)| {
                (high - height).abs() > 0.5 || (was - offset).abs() > height / 4.0
            })
        });
        if moved && height > 0.0 {
            self.window.set(Some((offset, height)));
        }
    }

    pub(super) fn identity_key(&self, scope: &Id) -> Option<(Option<String>, String)> {
        self.app
            .feed
            .with(|feed| self.identity(feed, scope).map(|id| (id.store, id.resolved)))
    }

    pub(super) fn step(&self, scope: &Id, step: ReaderStep) -> bool {
        let bound = self.bound.borrow().clone();
        if let Some(mut intent) = bound {
            if intent.scope != scope.as_str() {
                return true;
            }
            let geometry = self.geometry(scope.as_str());
            let offset = self.offset.borrow().unwrap_or(0.0);
            let source = anchors::source_at(&geometry, offset);
            let anchor = self.app.feed.with_untracked(|feed| {
                let current = self.identity(feed, scope)?;
                if current.store != intent.store || current.resolved != intent.resolved {
                    return None;
                }
                let cache = self.page(feed, &intent).map(|p| &p.cache).or_else(|| {
                    feed.detail(&DetailRef::Session {
                        id: intent.scope.clone(),
                    })
                });
                let anchor = source.filter(|source| {
                    transcript::page(cache).is_some_and(|page| {
                        page.messages
                            .iter()
                            .any(|message| transcript::anchor(message) == *source)
                    })
                });
                Some(anchor)
            });
            let Some(anchor) = anchor else { return true };
            intent.anchor = anchor;
            if matches!(step, ReaderStep::Older { .. } | ReaderStep::Newer) {
                anchors::scrolled(&geometry, self.holder, offset);
            }
            intent.step = step;
            self.app.transcript_step(intent)
        } else {
            false
        }
    }

    pub(super) fn older(&self, cursor: Option<String>, fallback: Action) {
        self.back.update(|n| *n = n.wrapping_add(1));
        let handled = match &fallback {
            Action::Older(scope) => {
                cursor.is_some_and(|cursor| self.step(scope, ReaderStep::Older { cursor }))
            }
            _ => false,
        };
        if !handled {
            run(self.app, fallback);
        }
    }

    pub(super) fn newer(&self, scope: &Id, fallback: Option<Action>) {
        if !self.step(scope, ReaderStep::Newer)
            && let Some(action) = fallback
        {
            run(self.app, action);
        }
    }

    pub(crate) fn bind(
        &self,
        base: Memo<Option<Shared<Transcript>>>,
    ) -> Memo<Option<Shared<Transcript>>> {
        let reader = self.clone();
        let identity = computed(move || {
            let scope = base.with(|base| base.as_ref().map(|t| t.scope.clone()))?;
            reader.app.feed.with(|feed| reader.identity(feed, &scope))
        });
        let reader = self.clone();
        effect(move || {
            let id = identity.get();
            if reader
                .bound
                .borrow()
                .as_ref()
                .map(|b| (&b.store, &b.scope, &b.resolved))
                == id.as_ref().map(|b| (&b.store, &b.scope, &b.resolved))
            {
                return;
            }
            reader.offset.take();
            // Another transcript: what the view showed and a row a reveal asked for were of
            // the last one.
            untracked(|| {
                reader.window.set(None);
                reader.pinned.set(None);
            });
            reader.kept.clear();
            if let Some(old) = reader.bound.replace(id) {
                untracked(|| reader.app.transcript_step(old));
            }
        });
        let reader = self.clone();
        let fetches = computed(move || {
            let Some(id) = identity.get() else {
                return Vec::new();
            };
            reader.app.feed.with(|feed| {
                let Some(page) = reader.page(feed, &id) else {
                    return Vec::new();
                };
                reader.app.session.with(|state| {
                    transcript::window_fetches(feed, Some(&page.cache), state.ui(&id.scope))
                        .into_iter()
                        .map(|token| Action::Fetch {
                            session: Id::from(id.scope.as_str()),
                            token,
                        })
                        .collect::<Vec<_>>()
                })
            })
        });
        let app = self.app;
        effect(move || {
            for fetch in fetches.get() {
                untracked(|| run(app, fetch));
            }
        });
        let reader = self.clone();
        computed(move || {
            let window = identity.get().and_then(|id| {
                reader.app.feed.with(|feed| {
                    let page = reader.page(feed, &id)?;
                    Some(reader.app.session.with(|state| {
                        Shared::new(transcript::reader_transcript(
                            &Id::from(id.scope.as_str()),
                            state.ui(&id.scope),
                            &page.cache,
                            feed,
                        ))
                    }))
                })
            });
            window.or_else(|| base.get())
        })
    }
}
