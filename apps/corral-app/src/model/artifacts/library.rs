//! Deliverables, the finder's default: what is worth reading or reviewing. The rule is
//! `corral_types::Artifact::deliverable`, which corrald applies before it pages: a current
//! reference or report, or evidence attached as featured. Routine proof stays with its task as
//! supporting evidence, folded under the preview; All artifacts keeps every log, record and
//! replaced version.

use corral_protocol::detail::{ArtifactNarrowing, DetailRef};
use corral_types::{Artifact, ArtifactGroup, Reference};

use crate::model::Id;
use crate::model::daemon::Feed;
use crate::model::work::loaded_task;

pub const SUBTITLE: &str = "Reports, references and featured results, newest first";
pub const SUBTITLE_ALL: &str =
    "Every artifact, newest first: logs, records and replaced versions included";
pub const PLACEHOLDER: &str = "Find: words, kind:report, task:T-12, project:site";
pub const HINT: &str = "Deliverables are current reports and references, and evidence attached as featured. Routine evidence stays with its task; All artifacts lists everything. Words match title, kind and reference; kind:, task: and project: narrow by that field.";
pub const HINT_ALL: &str = "Words match title, kind and reference; kind:, task: and project: narrow by that field. Every token must match.";
/// The empty library's way to everything else.
pub const TO_ALL: &str = "Show all artifacts";
/// The label of a featured evidence row's mark.
pub const FEATURED: &str = "featured";
pub const SUPPORTING: &str = "Supporting evidence";
pub const SUPPORTING_LOADING: &str = "Loading the task's evidence…";
pub const SUPPORTING_NONE: &str = "No other evidence attached to this task.";
/// The way from a task's supporting evidence to all of its artifacts.
pub const TASK_ALL: &str = "All of this task's artifacts";

/// The project owning a library reference (`corral:2`, `kind:1`); none for a task's (`T-12:3`).
/// A library item has no task detail to fall back on when the filter does not list it.
pub fn library_owner(reference: &str) -> Option<&str> {
    if Reference::parse(reference).is_some() {
        return None;
    }
    let (owner, ordinal) = reference.rsplit_once(':')?;
    let numbered = !ordinal.is_empty() && ordinal.bytes().all(|b| b.is_ascii_digit());
    (!owner.is_empty() && numbered).then_some(owner)
}

/// Every artifact of `project`'s library, newest first: corrald matches the owner exactly and
/// no words are sent, so a reference is found by equality among the rows, never through the
/// finder's filter grammar or as a substring of another reference.
pub fn library_list(project: &str) -> DetailRef {
    DetailRef::Artifacts {
        filter: None,
        narrowing: Some(ArtifactNarrowing {
            all: true,
            task: Some(project.to_owned()),
            ..ArtifactNarrowing::default()
        }),
    }
}

/// Said where Deliverables shows nothing: honest about what it holds, pointing to All. `owner`
/// is the project or task the filter narrows to, named when nothing else narrows it.
pub fn empty(query: &str, owner: Option<&str>) -> String {
    let query = query.trim();
    let only_owner = query.split_whitespace().all(|token| {
        let token = token.to_lowercase();
        token.starts_with("project:") || token.starts_with("task:")
    });
    if query.is_empty() {
        "No report, reference or featured result yet. Evidence, logs and records are under All artifacts.".into()
    } else if let (true, Some(owner)) = (only_owner, owner) {
        format!(
            "{owner} has no report, reference or featured result yet. Its evidence, logs and records are under All artifacts."
        )
    } else {
        format!("No deliverable matches “{query}”. All artifacts searches logs and records too.")
    }
}

/// A task's routine evidence: its evidence not featured and not replaced, newest first.
fn routine(rows: &[Artifact]) -> Vec<&Artifact> {
    let mut rows: Vec<&Artifact> = rows
        .iter()
        .filter(|row| {
            row.kind.group() == ArtifactGroup::Proof && !row.featured && row.replaced_by.is_none()
        })
        .collect();
    rows.sort_by(|a, b| b.at.cmp(&a.at).then(b.id.cmp(&a.id)));
    rows
}

/// One piece of supporting evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub reference: String,
    pub title: String,
    pub at: String,
}

/// The selected deliverable's task's supporting evidence, folded until opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Supporting {
    pub task: Id,
    /// Whether the fold is open.
    pub open: bool,
    /// The task's evidence; none while its detail is loading.
    pub items: Option<Vec<Item>>,
    /// `Supporting evidence · 6 files`, or without a count while loading.
    pub head: String,
}

/// The supporting evidence of a task-owned deliverable; none for a project's library item,
/// which belongs to no task.
pub fn supporting(feed: &Feed, artifact: &Artifact, open: bool) -> Option<Supporting> {
    if super::library(artifact) {
        return None;
    }
    let items = loaded_task(feed, &artifact.task).map(|detail| {
        routine(&detail.artifacts)
            .into_iter()
            .map(|row| Item {
                reference: row.reference(),
                title: row.title.clone(),
                at: crate::model::work::stamp_at(row.at, feed),
            })
            .collect::<Vec<_>>()
    });
    let head = match items.as_ref().map(Vec::len) {
        // A task with no routine evidence has nothing to fold away.
        Some(0) => return None,
        None => SUPPORTING.to_owned(),
        Some(1) => format!("{SUPPORTING} · 1 file"),
        Some(n) => format!("{SUPPORTING} · {n} files"),
    };
    Some(Supporting {
        task: Id::from(artifact.task.as_str()),
        open,
        items,
        head,
    })
}
