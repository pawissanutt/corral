//! Activity › Inbox: the owner's actions on the page, each through `model::inbox`'s reducer so
//! its operations go out as every other engine operation does.

use nsh_core::prelude::Signal;

use crate::model::DataState;
use crate::model::id::IdSupply;
use crate::model::inbox::State;
use crate::model::projects::Scope;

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
}
