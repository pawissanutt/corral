//! Etag-aware, bounded app details. Page tokens are opaque and selector-bound.
use corral_types::{
    GateAttemptPage, SystemAt, SystemData, SystemLens, SystemLenses, SystemMap, SystemReview,
    SystemRuntime, UsageBy,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
pub mod artifact;
pub mod closed;
pub mod diagram;
pub mod diagram_compare;
pub mod git_history;
pub mod inbox;
pub mod plan;
pub mod question;
pub mod review;
pub mod session;
pub mod session_files;
pub mod session_parts;
pub mod task;
pub mod timeline;
pub mod usage;
pub mod versioned_files;
pub use artifact::*;
pub use closed::*;
pub use diagram::*;
pub use diagram_compare::*;
pub use git_history::*;
pub use inbox::*;
pub use plan::*;
pub use question::*;
pub use review::*;
pub use session::*;
pub use session_files::*;
pub use session_parts::*;
pub use task::*;
pub use timeline::*;
pub use usage::*;
pub use versioned_files::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DetailRef {
    Task {
        id: String,
    },
    Plan {
        id: String,
    },
    Review {
        task: String,
    },
    /// `gate-attempt.v1`: latest log bytes, or a page ending at the given byte offset.
    /// Use the returned `start` as `before` to read older output, not `DetailGet.page`.
    GateAttempt {
        task: String,
        attempt: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<u64>,
    },
    ReviewFile {
        task: String,
        path: String,
    },
    /// `system.v1`: project map, or the children of a node.
    SystemMap {
        project: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Option<crate::schema_types::SystemAt>")]
        at: Option<SystemAt>,
    },
    /// `system.v1`: project runtime units and edges at its observed head.
    /// Entry rows and per-container detector coverage require both
    /// `system.runtime.v1` and `system.entries.v1`. Empty `detectors` means no detector applied.
    SystemRuntime {
        project: String,
    },
    /// `system.v1`: data types, has edges and per-language coverage at the project head
    /// or an explicitly selected full Git commit ID.
    SystemData {
        project: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<String>,
    },
    /// `system.v1`: saved lens summaries at the observed project head.
    SystemLenses {
        project: String,
    },
    /// `system.v1`: a checked lens at the observed head or the selected Git revision.
    SystemLens {
        project: String,
        /// Lens ID, or its exact repository-relative file path (e.g. for a malformed file).
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<String>,
    },
    /// `system.v1`: impact of the latest submitted worker change. Runtime rows
    /// and summaries require `system.runtime.v1`; entry point changes and
    /// summaries require `system.entries.v1`; lens impact requires `system.lenses.v2`;
    /// data model changes and summaries require `system.data.v1`.
    SystemReview {
        task: String,
        /// The head's map level and entry point scope; the project level when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Option<crate::schema_types::SystemAt>")]
        at: Option<SystemAt>,
    },
    Session {
        id: String,
    },
    SessionItem {
        id: String,
        token: String,
    },
    SessionCards {
        id: String,
    },
    SessionModels {
        id: String,
    },
    SessionChild {
        id: String,
        child: String,
    },
    SessionJobs {
        id: String,
    },
    SessionJobOutput {
        id: String,
        job: String,
    },
    SessionChanges {
        id: String,
        comparison: ChangesComparison,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<String>,
    },
    SessionChangeFile {
        id: String,
        comparison: ChangesComparison,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<String>,
        path: String,
    },
    /// A directory within a session's dedicated worktree. The empty path names its root.
    SessionFiles {
        id: String,
        path: String,
        /// Optional case-insensitive filename substring, within this directory only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter: Option<String>,
    },
    /// `session.file_search.v1`: fuzzy file paths in the session's dedicated worktree, no pagination.
    SessionFileSearch {
        id: String,
        /// Nonempty UTF-8 text, at most `SESSION_FILE_SEARCH_QUERY_MAX_BYTES` bytes, no controls.
        query: String,
        /// Maximum result count, from 1 to `SESSION_FILE_SEARCH_LIMIT_MAX` inclusive.
        #[schemars(range(min = 1, max = SESSION_FILE_SEARCH_LIMIT_MAX))]
        limit: u16,
    },
    /// The current regular file at a worktree-relative path, not a diff or committed blob.
    SessionFile {
        id: String,
        path: String,
    },
    /// One bounded chunk of a worktree-relative HTML file (`session.html.v1`).
    /// Does not accept a page token or conditional etag.
    SessionFileChunk {
        id: String,
        path: String,
        /// Byte position, a multiple of `SESSION_HTML_CHUNK_BYTES`. Start at zero.
        offset: u64,
        /// Omit for the first read. Echo the returned revision for subsequent reads.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        revision: Option<String>,
    },
    SessionUsage {
        id: String,
    },
    SessionContext {
        id: String,
    },
    SessionPlan {
        id: String,
    },
    /// The plan document of one submission: `card` is its `plan_review` card, so a page never
    /// belongs to another submission.
    SessionPlanModeDoc {
        id: String,
        card: String,
    },
    SessionEvents {
        id: String,
    },
    SessionCommands {
        id: String,
    },
    BuildBoard {
        id: String,
    },
    BuildPlanTask {
        id: String,
        key: String,
    },
    /// The whole text of the board-plan confirmation `card`, which its card clips to a bounded
    /// frame: every routing menu entry and task prediction. Served as `BuildPlanTask` pages
    /// whose `key` is the card id.
    BuildPlanCard {
        id: String,
        card: String,
    },
    BuildRecord {
        id: String,
    },
    Terminal {
        id: String,
    },
    Timeline {
        from: String,
        to: String,
        by: TimelineBy,
    },
    Burnup {
        scope: String,
    },
    UsageSeries {
        /// Inclusive local date (`YYYY-MM-DD`).
        from: String,
        /// Exclusive local date; a range may span at most 366 days.
        to: String,
        #[schemars(with = "Option<crate::schema_types::UsageBy>")]
        by: Option<UsageBy>,
        /// Fixed minutes east of UTC (`-1439..=1439`), used when no zone is given.
        utc_offset_minutes: i16,
        /// IANA time zone name for local day boundaries, including clock changes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        time_zone: Option<String>,
    },
    /// An artifact's content; a citation naming a section (`T-12:3#goal`) serves that
    /// section's source as the engine cuts it.
    Artifact {
        reference: String,
    },
    /// `artifact.diagram.v1`: check the complete artifact at an exact canonical reference.
    ArtifactDiagram {
        reference: String,
    },
    /// `artifact.diagram.v1`: resolve one recipe ID at the previously returned blob digest.
    ArtifactDiagramElement {
        reference: String,
        sha256: String,
        element: String,
    },
    /// `artifact.diagram.compare.v1`: the recipe's evidence at its pinned commit beside the
    /// same bindings at `target`, and the selected element's evidence on both sides.
    ArtifactDiagramCompare {
        reference: String,
        sha256: String,
        target: CompareTarget,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        element: Option<String>,
    },
    /// Whether an artifact citation (`T-12:3`, `T-12:3#goal`) resolves, without its content
    /// (`citations.v1`).
    Citation {
        reference: String,
    },
    Artifacts {
        /// Whitespace-separated words, all of which must match.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        narrowing: Option<ArtifactNarrowing>,
    },
    /// Attachment bytes are returned as `DetailBody::Artifact`, as in the chat wire.
    Attachment {
        entry: String,
        id: String,
    },
    /// `inbox.v1`: the owner's Inbox, To review or (with `history`) History, narrowed to one
    /// project and to items matching every word of `filter`.
    Inbox {
        #[serde(default)]
        history: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        filter: Option<String>,
    },
    /// Closed tasks, newest first; `before` is a page's opaque `older` anchor.
    Closed {
        before: Option<String>,
    },
    /// Local branches for a configured project ID, ordered by tip commit recency
    /// with a refname tie-break. A changed list requires restarting the walk.
    ProjectBranches {
        project: String,
    },
    /// `git.history.v1`: a configured project's commit graph on a local branch, or on the
    /// project checkout's `HEAD` when `branch` is absent. Read-only; see `GitHistoryPage`.
    GitHistory {
        project: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        branch: Option<String>,
    },
    /// `documents.v1`: a configured project's Insight › Documents tree, folders and
    /// documents in name order. Empty until the owner curates it.
    Documents {
        project: String,
    },
    /// `documents.v1`: one document of `project` with its revisions, newest first. A
    /// document of another project is `not_found`, never served across projects.
    Document {
        project: String,
        id: String,
    },
    /// `documents.v1`: the content of revision `revision`'s source, served as
    /// `DetailBody::Artifact` only while that source still belongs to `project` (checked at
    /// every read); otherwise `not_found`. Documents reads content through this, never
    /// through the unscoped `Artifact`.
    DocumentSource {
        project: String,
        id: String,
        revision: u32,
    },
    /// `documents.v1`: whether `reference` (the revision's source, or a task or evidence it
    /// links) may be opened from this document now: `DetailBody::DocumentOpen` while it still
    /// belongs to `project`, else `not_found`. `attempt` is chosen by the client so that each
    /// open is a fresh read rather than a held answer.
    DocumentOpen {
        project: String,
        id: String,
        revision: u32,
        reference: String,
        #[serde(default)]
        attempt: u64,
    },
    /// `files.versioned.v1`: pin a local branch/HEAD or exact dedicated worktree for navigation.
    FileVersion {
        project: String,
        selection: FileVersionSelection,
    },
    /// `files.versioned.v1`: read from an exact source. Reauthorized on every request.
    VersionedFile {
        target: VersionedFileTarget,
        operation: VersionedFileOperation,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DetailGet {
    #[serde(flatten)]
    pub target: DetailRef,
    pub etag: Option<String>,
    /// An opaque continuation token from `DetailReply.next`. For session parts,
    /// the `after` token is at most 128 bytes.
    pub page: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DetailReply {
    pub etag: String,
    pub as_of: String,
    pub seq: u64,
    pub next: Option<String>,
    /// None means not modified, not an empty or unavailable detail.
    pub body: Option<DetailBody>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", content = "body", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum DetailBody {
    Task(TaskDetail),
    Plan(PlanDetail),
    Review(ReviewDetail),
    GateAttempt(#[schemars(with = "crate::schema_types::GateAttemptPage")] GateAttemptPage),
    ReviewFile(PatchPage),
    SystemMap(#[schemars(with = "crate::schema_types::SystemMap")] SystemMap),
    SystemRuntime(#[schemars(with = "crate::schema_types::SystemRuntime")] SystemRuntime),
    SystemData(#[schemars(with = "crate::schema_types::SystemData")] SystemData),
    SystemLenses(#[schemars(with = "crate::schema_types::SystemLenses")] SystemLenses),
    SystemLens(#[schemars(with = "crate::schema_types::SystemLens")] SystemLens),
    SystemReview(#[schemars(with = "crate::schema_types::SystemReview")] SystemReview),
    Session(SessionPage),
    SessionItem(SessionItemPage),
    SessionCards(SessionCards),
    SessionModels(SessionModels),
    SessionChild(SessionChildDetail),
    SessionJobs(SessionJobs),
    SessionJobOutput(JobOutputPage),
    SessionChanges(SessionChanges),
    SessionChangeFile(PatchPage),
    SessionFiles(SessionFiles),
    SessionFileSearch(SessionFileSearch),
    SessionFile(SessionFile),
    SessionFileChunk(SessionFileChunk),
    SessionUsage(SessionUsage),
    SessionContext(SessionContext),
    SessionPlan(SessionPlan),
    SessionPlanModeDoc(PlanModeDocPage),
    SessionEvents(SessionEventsPage),
    SessionCommands(SessionCommands),
    BuildBoard(BuildBoard),
    BuildPlanTask(BuildPlanTaskPage),
    BuildRecord(BuildRecord),
    Terminal(TerminalSnapshot),
    Timeline(TimelinePage),
    Burnup(Burnup),
    UsageSeries(UsageSeries),
    Artifact(ArtifactPage),
    ArtifactDiagram(ArtifactDiagramDetail),
    ArtifactDiagramElement(DiagramElementDetail),
    ArtifactDiagramCompare(DiagramCompareDetail),
    Citation(CitationDetail),
    Artifacts(ArtifactsPage),
    Inbox(InboxPage),
    Closed(ClosedPage),
    ProjectBranches(ProjectBranchesPage),
    GitHistory(GitHistoryPage),
    Documents(#[schemars(with = "crate::schema_types::DocumentTree")] corral_types::DocumentTree),
    Document(
        #[schemars(with = "crate::schema_types::DocumentDetail")] corral_types::DocumentDetail,
    ),
    DocumentOpen(DocumentOpened),
    VersionedFile(VersionedFileDetail),
    #[serde(other, deserialize_with = "skip_body")]
    Other,
}

/// A Documents open corrald allowed: the reference, still in the document's project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DocumentOpened {
    pub reference: String,
    /// When `reference` is an artifact: its catalog row, looked up by that exact reference
    /// with the check, so a client opens it without searching or paging the catalog. Its
    /// `project` is the document's. An older corrald sends none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<crate::schema_types::Artifact>")]
    pub artifact: Option<corral_types::Artifact>,
}

fn skip_body<'de, D: serde::Deserializer<'de>>(body: D) -> Result<(), D::Error> {
    serde::de::IgnoredAny::deserialize(body).map(|_| ())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProjectBranchesPage {
    /// At most 100 UTF-8 local branch names; use `DetailReply.next` to continue.
    pub branches: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PatchPage {
    pub path: String,
    /// At most 48 KiB; remaining text is fetched with DetailReply.next.
    pub patch: String,
    pub truncated: bool,
    /// Immutable identity of the run whose stored diff is being paged.
    #[serde(default)]
    pub candidate: Option<ReviewCandidate>,
    /// For a task's stored patch: the head of the submission it belongs to, whatever the task's
    /// status, so a page can be told from another submission's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// For a task's stored patch: the base commit its submission recorded with it (`done`'s
    /// `base_sha`), whatever the task's status; absent for submissions made before it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// For a task's stored patch: the project its submission recorded `head` and `base` in,
    /// which the task may have left since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// The file's path at the base, decoded, when the patch renames or copies it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn gate_attempt_can_request_tail_without_before() {
        let selector = json!({"kind": "gate_attempt", "task": "T-4", "attempt": "gate-id"});
        let tail = DetailRef::GateAttempt {
            task: "T-4".into(),
            attempt: "gate-id".into(),
            before: None,
        };
        assert_eq!(
            serde_json::from_value::<DetailRef>(selector.clone()).unwrap(),
            tail
        );
        assert_eq!(serde_json::to_value(&tail).unwrap(), selector);

        // A byte cursor above the u32 range is still a valid selector.
        let mut older = selector;
        older["before"] = json!(u64::from(u32::MAX) + 1);
        assert!(
            matches!(serde_json::from_value::<DetailRef>(older).unwrap(),
            DetailRef::GateAttempt { before: Some(offset), .. } if offset == u64::from(u32::MAX) + 1)
        );
    }

    #[test]
    fn unknown_detail_body_is_skipped() {
        assert_eq!(
            serde_json::from_value::<DetailBody>(json!({
                "kind": "future_detail", "body": {"unknown": true}
            }))
            .unwrap(),
            DetailBody::Other
        );
    }
}
