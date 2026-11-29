use corral_protocol::detail::{DetailRef, SessionPage as Served};
use corral_protocol::rows::{AssistantKind, AssistantRow};
use corral_types::Run;

use crate::model::Id;
use crate::model::daemon::Feed;
use crate::model::work::session_task;

use super::{SessionRole, log::ended_run, transcript};

/// The facts a page context is made from, owned so the context can borrow them.
pub struct Facts {
    pub role: SessionRole,
    pub task: Option<Id>,
}

impl Facts {
    pub fn of(feed: &Feed, id: &Id) -> Self {
        let cache = feed.detail(&DetailRef::Session { id: id.to_string() });
        let page = transcript::page(cache);
        let row = crate::model::assistant::row(feed, id.as_str());
        let run = feed.agents.get(id.as_str());
        let ended = run
            .is_none()
            .then(|| ended_run(feed, id.as_str()))
            .flatten();
        let task = run
            .map(|row| row.run.task.clone())
            .or_else(|| ended.map(|run| run.task.clone()))
            .or_else(|| page.and_then(|page| page.task.clone()))
            .or_else(|| session_task(id).map(str::to_owned))
            .map(|task| Id::from(task.as_str()));
        Self {
            role: role_of(id.as_str(), page, row, run.map(|row| &row.run).or(ended)),
            task,
        }
    }
}

fn role_of(
    id: &str,
    page: Option<&Served>,
    row: Option<&AssistantRow>,
    run: Option<&Run>,
) -> SessionRole {
    if row.is_some_and(crate::model::agents::is_code) {
        return SessionRole::Code;
    }
    if let Some(page) = page {
        return SessionRole::of(&page.role);
    }
    if id.contains("/child/") {
        return SessionRole::Child;
    }
    if let Some(row) = row {
        return match row.kind {
            AssistantKind::Build => SessionRole::Build,
            _ => SessionRole::Assistant,
        };
    }
    if id.starts_with("B-") {
        return SessionRole::Build;
    }
    if id == crate::model::assistant::QUICK || id.starts_with("A-") {
        return SessionRole::Assistant;
    }
    if let Some(run) = run {
        return SessionRole::of(run.role.as_str());
    }
    if id.ends_with("/reviewer") {
        return SessionRole::Reviewer;
    }
    if session_task(id).is_some() {
        return SessionRole::Worker;
    }
    SessionRole::Other("agent".into())
}
