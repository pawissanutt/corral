//! Insight's System map state: the owner's actions on the map, and Escape, which clears a
//! typed filter, then goes up a level, then lets go of the pick.

use corral_types::SystemAt;

use crate::model::projects::Scope;
use crate::model::system::{Action, Node, Pick};
use crate::model::{Destination, Id};

use super::AppState;

impl AppState {
    /// An action on Insight › Git history.
    pub fn history_act(&self, action: crate::model::history::Action) {
        self.history.update(|state| state.act(action));
    }

    /// An action on Insight › Documents.
    pub fn documents_act(&self, action: crate::model::documents::Action) {
        self.documents.update(|state| state.act(action));
    }

    /// Insight › Documents scoped to the artifact's project with its Add form open, the exact
    /// reference bound; Cancel comes back here (`close_documents_form`).
    pub fn add_to_documents(&self, adding: crate::model::documents::Adding) {
        nsh_core::prelude::batch(|| {
            let (selected, full) = self
                .artifacts
                .with_untracked(|state| (state.selected.clone(), state.full.clone()));
            let back = crate::model::documents::Back {
                reference: adding.reference.clone(),
                scope: self.project_scope(),
                selected,
                full,
            };
            let opened = self.documents.with_untracked(|state| state.opened);
            self.set_scope(Scope::Project(Id::from(adding.project.as_str())));
            self.documents.set(crate::model::documents::State::adding(
                &adding, back, opened,
            ));
            self.go(Destination::Documents);
        });
    }

    /// Closes the open curation form; one opened from an artifact returns to that artifact in the
    /// scope the owner had, changing nothing.
    pub fn close_documents_form(&self) {
        let back = self.documents.with_untracked(|state| state.back.clone());
        nsh_core::prelude::batch(|| {
            self.documents_act(crate::model::documents::Action::Form(None));
            if let Some(back) = back {
                self.set_scope(back.scope);
                // As the owner left it: a full-size or supporting artifact outside the results
                // stays open rather than the selection falling back to another one.
                self.artifacts.update(|state| {
                    state.selected = back.selected.or(Some(back.reference));
                    state.full = back.full;
                });
                self.go(Destination::Artifacts);
            }
        });
    }

    /// Insight › Documents scoped to `project`, optionally pinned to a recorded revision.
    pub fn open_document(&self, project: Id, id: Id, revision: Option<u32>) {
        use crate::model::documents::{State, document_target};
        nsh_core::prelude::batch(|| {
            self.set_scope(Scope::Project(project.clone()));
            let mut state = State::at_document(project.as_str(), id.as_str());
            state.revision = revision;
            self.documents.set(state);
            self.go(Destination::Documents);
        });
        if revision.is_some() {
            // A History link can know about a revision newer than the held document detail.
            self.refresh(document_target(project.as_str(), id.as_str()));
        }
    }

    pub fn system_act(&self, action: Action) {
        self.system.update(|state| {
            state.act(action);
        });
    }

    /// Escape while the map is the page: whether it did anything.
    pub(super) fn escape_system(&self) -> bool {
        let mut done = false;
        self.system.update(|state| {
            done = if state.filter.is_empty() {
                state.act(Action::Up)
            } else {
                state.act(Action::Filter(String::new()))
            };
        });
        done
    }
}

impl AppState {
    /// An action on task `task`'s Impact; another task's pick is let go first.
    pub fn impact_act(&self, task: &str, action: crate::model::review::impact::Action) {
        self.impact.update(|state| {
            state.follow(task);
            state.act(action);
        });
    }

    /// Insight › Structure scoped to `project` (the one scope every place shares, as the
    /// System page's own project picker sets it), at `trail` with `node` selected: a place
    /// `impact::reach` found on that page's own map.
    pub fn open_in_system(&self, project: Id, trail: Vec<SystemAt>, node: Node) {
        self.set_scope(Scope::Project(project.clone()));
        self.system.update(|state| {
            state.follow(project.as_str());
            state.view = crate::model::system::View::Structure;
            state.trail = trail;
            state.filter.clear();
            state.picked = Some(Pick::Node(node));
        });
        self.go(Destination::Structure);
    }
}
