//! Live records the app can open, by their owned daemon ids, and the selection every form shares.

use corral_protocol::assistant::ContextRef;
use corral_protocol::detail::DetailRef;

use crate::model::files::FileTarget;
use crate::model::id::Id;
use crate::model::nav::Destination;

/// The kind of a live record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LiveKind {
    Task,
    Plan,
    Session,
    Review,
}

impl LiveKind {
    /// The kind as `ContextRef.kind` and palette ids name it.
    pub const fn slug(self) -> &'static str {
        match self {
            LiveKind::Task => "task",
            LiveKind::Plan => "plan",
            LiveKind::Session => "session",
            LiveKind::Review => "review",
        }
    }
}

/// A daemon record to open: a task, a plan (a parent task), a session of any role (a run
/// `T-1_R1`, a chat `quick` or `A-n`, a build `B-…`), or the candidate of a task under review.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Live {
    Task(Id),
    Plan(Id),
    Session(Id),
    Review(Id),
}

impl Live {
    pub fn kind(&self) -> LiveKind {
        match self {
            Live::Task(_) => LiveKind::Task,
            Live::Plan(_) => LiveKind::Plan,
            Live::Session(_) => LiveKind::Session,
            Live::Review(_) => LiveKind::Review,
        }
    }

    pub fn id(&self) -> &Id {
        match self {
            Live::Task(id) | Live::Plan(id) | Live::Session(id) | Live::Review(id) => id,
        }
    }

    /// The place the record belongs to: Tasks for a task, a plan and a review candidate,
    /// Sessions for a session.
    pub fn owner(&self) -> Destination {
        match self {
            Live::Task(_) | Live::Plan(_) | Live::Review(_) => Destination::Tasks,
            Live::Session(_) => Destination::Sessions,
        }
    }

    /// The record whose page shows this one: a plan is a task with children and a review
    /// candidate a task in Review, so both open the task's page.
    pub fn page(&self) -> Live {
        match self {
            Live::Task(id) | Live::Plan(id) | Live::Review(id) => Live::Task(id.clone()),
            Live::Session(id) => Live::Session(id.clone()),
        }
    }

    /// The bounded reference Ask attaches for "Ask about this".
    pub fn context(&self, rev: Option<u64>) -> ContextRef {
        ContextRef {
            kind: self.kind().slug().to_owned(),
            id: self.id().to_string(),
            rev,
        }
    }

    /// The detail that shows the record.
    pub fn detail(&self) -> DetailRef {
        let id = self.id().to_string();
        match self {
            Live::Task(_) => DetailRef::Task { id },
            Live::Plan(_) => DetailRef::Plan { id },
            Live::Session(_) => DetailRef::Session { id },
            Live::Review(_) => DetailRef::Review { task: id },
        }
    }
}

/// The live record selected in each domain, shared by every form and the palette.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Selection {
    pub task: Option<Id>,
    pub plan: Option<Id>,
    pub session: Option<Id>,
    pub review: Option<Id>,
}

impl Selection {
    pub fn get(&self, kind: LiveKind) -> Option<&Id> {
        match kind {
            LiveKind::Task => self.task.as_ref(),
            LiveKind::Plan => self.plan.as_ref(),
            LiveKind::Session => self.session.as_ref(),
            LiveKind::Review => self.review.as_ref(),
        }
    }

    /// Selects the record in its own domain, leaving the others' selections alone.
    pub fn set(&mut self, live: &Live) {
        let id = Some(live.id().clone());
        match live.kind() {
            LiveKind::Task => self.task = id,
            LiveKind::Plan => self.plan = id,
            LiveKind::Session => self.session = id,
            LiveKind::Review => self.review = id,
        }
    }
}

/// One page above a destination, for real and synthetic feeds: a task's or a session's, or a
/// project file opened over whatever page it was opened from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Route {
    Live(Live),
    File(FileTarget),
    /// Insight › Files pushed over the phone's page in view by Open file, so Back returns to
    /// that page as it was, `over` the destination in view then. What it shows is Files' own
    /// state.
    Files {
        over: Destination,
    },
}

impl Route {
    /// The place the page belongs to. A file belongs to the page it was opened over; opened on
    /// its own, it stands over Home.
    pub fn owner(&self) -> Destination {
        match self {
            Route::Live(live) => live.owner(),
            Route::File(_) => Destination::Home,
            Route::Files { .. } => Destination::Files,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_records_name_their_owner_detail_and_context() {
        let plan = Live::Plan(Id::from("T-885"));
        assert_eq!(plan.owner(), Destination::Tasks);
        assert_eq!(plan.page(), Live::Task(Id::from("T-885")));
        assert_eq!(plan.detail(), DetailRef::Plan { id: "T-885".into() });
        let context = plan.context(Some(3));
        assert_eq!(
            (context.kind.as_str(), context.id.as_str()),
            ("plan", "T-885")
        );
        let chat = Live::Session(Id::from("quick"));
        assert_eq!(chat.owner(), Destination::Sessions);
        assert_eq!(chat.detail(), DetailRef::Session { id: "quick".into() });
        assert_eq!(chat.page(), chat);
    }

    #[test]
    fn selecting_one_domain_keeps_the_others() {
        let mut selection = Selection::default();
        selection.set(&Live::Task(Id::from("T-1")));
        selection.set(&Live::Plan(Id::from("T-2")));
        assert_eq!(selection.get(LiveKind::Task).map(Id::as_str), Some("T-1"));
        assert_eq!(selection.get(LiveKind::Plan).map(Id::as_str), Some("T-2"));
    }
}
