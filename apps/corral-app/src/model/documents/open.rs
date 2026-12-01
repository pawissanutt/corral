//! Opening what a document names (its source, a linked task or evidence) waits for corrald to
//! check it against the project at that moment: a held detail authorizes nothing, since a task
//! may have moved to another project without the page hearing of it.

use std::sync::atomic::{AtomicU64, Ordering};

use corral_protocol::detail::{DetailBody, DetailRef};

use super::State;
use crate::model::daemon::Feed;

/// Every check's `attempt`, unique for the life of the app (and so of the feed's cache): the
/// page's state is reset by a project switch or a deep link, but a reply held from before it
/// must never answer a later press.
static ATTEMPTS: AtomicU64 = AtomicU64::new(0);

/// Where an allowed open goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Go {
    /// The artifact, opened in Activity › Artifacts.
    Artifact(String),
    /// An allowed artifact with the catalog row corrald returned with the check, opened by
    /// that exact row (an older corrald returns none: [`Go::Artifact`]).
    Checked(Box<corral_types::Artifact>),
    /// The task's page.
    Task(String),
}

/// An open waiting for corrald's check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opening {
    /// The check: a `DocumentOpen` read of its own, never a held answer.
    pub target: DetailRef,
    pub go: Go,
}

impl State {
    /// Starts the check of opening `go` from revision `revision` of the open document.
    pub(super) fn check(&mut self, revision: u32, go: Go) {
        let (Some(project), Some(super::Item::Document(id))) = (&self.project, &self.at) else {
            return;
        };
        let reference = match &go {
            Go::Artifact(reference) | Go::Task(reference) => reference.clone(),
            Go::Checked(row) => row.reference(),
        };
        self.opening = Some(Opening {
            target: DetailRef::DocumentOpen {
                project: project.clone(),
                id: id.clone(),
                revision,
                reference,
                attempt: ATTEMPTS.fetch_add(1, Ordering::Relaxed).wrapping_add(1),
            },
            go,
        });
    }
}

/// What the waiting open's check came to: none while corrald has not answered it, the open
/// when corrald allowed it, else why not.
pub fn checked(state: &State, feed: &Feed) -> Option<Result<Go, String>> {
    let opening = state.opening.as_ref()?;
    let cache = feed.detail(&opening.target)?;
    if cache.loading {
        return None;
    }
    if let Some(error) = &cache.error {
        return Some(Err(format!(
            "Not opened: corrald no longer serves it from this document ({})",
            error.message
        )));
    }
    match cache.body() {
        Some(DetailBody::DocumentOpen(opened)) if !cache.stale => Some(Ok(match &opening.go {
            Go::Artifact(_) | Go::Checked(_) => match &opened.artifact {
                Some(row) if row.reference() == opened.reference => {
                    Go::Checked(Box::new(row.clone()))
                }
                _ => Go::Artifact(opened.reference.clone()),
            },
            Go::Task(_) => Go::Task(opened.reference.clone()),
        })),
        _ => None,
    }
}
