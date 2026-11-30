//! Activity › Inbox: the owner's actions on the page, each through `model::inbox`'s reducer so
//! its operations go out as every other engine operation does.

use nsh_core::prelude::Signal;

use corral_protocol::detail::DetailRef;
use corral_types::placement::PlacementDestination;

use crate::model::documents;
use crate::model::id::IdSupply;
use crate::model::inbox::State;
use crate::model::projects::Scope;
use crate::model::{DataState, Id};

use super::{AppState, source::StateSource};

/// The page's state per data source, each with its own operation ids.
pub(super) fn source(data: Signal<DataState>, namespace: &str) -> StateSource<State> {
    let state = |suffix: &str| State::new(IdSupply::new(format!("{namespace}-{suffix}")));
    StateSource::new(data, state("id"), state("if"))
}

impl AppState {
    /// Tracked: the project scope the Inbox reads, resolved against the feed.
    pub fn inbox_scope(&self) -> Scope {
        let scope = self.project_scope();
        self.feed.with(|feed| scope.resolved(feed))
    }

    /// To review (false) or History (true).
    pub fn inbox_view(&self, history: bool) {
        self.inbox.update(|state| state.view(history));
    }

    pub fn inbox_search(&self, words: &str) {
        self.inbox.update(|state| state.search(words));
    }

    /// Selects an item; an unread one is marked read once.
    pub fn inbox_select(&self, id: &str) {
        let scope = nsh_core::prelude::untracked(|| self.inbox_scope());
        let pending = self.watching.with_untracked(|watching| {
            watching.values().any(|sent| {
                matches!(&sent.op, corral_types::Op::InboxRead { id: sent, read: true } if sent == id)
            })
        });
        self.reduce(self.inbox, |state: &mut State, feed, _, _| {
            state.select(feed, &scope, id, pending)
        });
    }

    pub fn inbox_unread(&self, id: &str) {
        self.reduce(self.inbox, |state: &mut State, _, _, _| state.unread(id));
    }

    pub fn inbox_acknowledge(&self, id: &str) {
        self.reduce(self.inbox, |state: &mut State, _, _, _| {
            state.acknowledge(id)
        });
    }

    /// Accepts a document placement as proposed.
    pub fn inbox_accept(&self, id: &str, project: Option<String>) {
        self.reduce(self.inbox, |state: &mut State, _, _, _| {
            state.accept(id, project)
        });
    }

    /// Dismisses a document placement; Documents is unchanged.
    pub fn inbox_dismiss(&self, id: &str, project: Option<String>) {
        self.reduce(self.inbox, |state: &mut State, _, _, _| {
            state.dismiss(id, project)
        });
    }

    /// Opens Redirect and reads the project's library again, so the destinations offered are
    /// the library as it is now.
    pub fn inbox_redirect(&self, id: &str, project: &str) {
        self.inbox.update(|state| state.redirect_open(id, project));
        self.refresh(documents::tree_target(project));
    }

    pub fn inbox_redirect_cancel(&self) {
        self.inbox.update(State::redirect_cancel);
    }

    pub fn inbox_redirect_filter(&self, words: &str) {
        self.inbox.update(|state| state.redirect_filter(words));
    }

    /// Picks a destination from the library shown; nothing is sent.
    pub fn inbox_redirect_pick(&self, destination: PlacementDestination) {
        self.reduce(self.inbox, |state: &mut State, feed, _, _| {
            state.redirect_pick(feed, destination);
            Vec::new()
        });
    }

    pub fn inbox_redirect_new_folder(&self, name: &str) {
        self.inbox.update(|state| state.redirect_new_folder(name));
    }

    /// Sends the picked destination exactly as shown.
    pub fn inbox_redirect_confirm(&self) {
        self.reduce(self.inbox, |state: &mut State, _, _, _| {
            state.redirect_confirm()
        });
    }

    /// corrald answered placement decision `key`, whatever page shows: only the decision this
    /// state sent settles it, never another operation or another data source's. Either way the
    /// held Inbox lists and the project's held library and documents are read again: after an
    /// applied one they changed, and after a refusal the next Redirect is reviewed against the
    /// library as it is now. Nothing is sent again.
    pub(super) fn inbox_settled(&self, key: &Id, applied: bool) {
        let mut daemon_sent = None;
        self.inbox.update_for(DataState::Daemon, |state| {
            if state.sent.as_ref().is_some_and(|sent| sent.key == *key) {
                daemon_sent = state.settled(applied);
            }
        });
        if daemon_sent.is_none() {
            // The sample serves every list again itself after an operation.
            self.inbox.update_for(DataState::Fixture, |state| {
                if state.sent.as_ref().is_some_and(|sent| sent.key == *key) {
                    _ = state.settled(applied);
                }
            });
        }
        let Some(sent) = daemon_sent.filter(|_| self.data.get_untracked() == DataState::Daemon)
        else {
            return;
        };
        let held: Vec<DetailRef> = self.feed.with_untracked(|feed| {
            feed.details
                .values()
                .map(|cache| cache.target.clone())
                .filter(|target| match target {
                    DetailRef::Inbox { .. } => true,
                    DetailRef::Documents { project } | DetailRef::Document { project, .. } => {
                        sent.project.as_deref() == Some(project.as_str())
                    }
                    _ => false,
                })
                .collect()
        });
        held.into_iter().for_each(|target| self.refresh(target));
    }

    /// Insight › Documents at `document` of `project`, showing exactly `revision`.
    pub fn inbox_open_document(&self, project: &str, document: &str, revision: u32) {
        self.open_document(Id::from(project), Id::from(document));
        self.documents_act(documents::Action::Revision(Some(revision)));
    }
}
