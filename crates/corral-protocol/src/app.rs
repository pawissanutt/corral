//! Device-bound app sessions and bounded CONTROL-only operations.
use corral_types::{Event, RouteDraft, RoutingMenuEntry, WorkerRoutePreview};

use crate::device::DeviceInfo;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const APP_SESSION: &str = "app.session";
pub const DETAIL_GET: &str = "detail.get";
pub const CHANGES_PAGE: &str = "changes.page";
pub const SEEN_ADVANCE: &str = "seen.advance";
/// Predict a draft task's fresh-worker route and read back the routing-label menu.
pub const ROUTE_PREVIEW: &str = "route.preview";
/// The daemon answers `route.preview` and annotates board-plan tasks with their routes.
pub const ROUTE_PREVIEW_V1: &str = "route.preview.v1";
pub const CHANGES_V1: &str = "changes.v1";
/// Opt in to the `landing` progress event in activity pages and details. The completed
/// `landed` event is part of the baseline and is always served.
pub const ACTIVITY_LANDING_V1: &str = "activity.landing.v1";
pub const PLANS_V1: &str = "plans.v1";
pub const PROJECTS_V1: &str = "projects.v1";
pub const AGENTS_V1: &str = "agents.v1";
pub const SESSION_V1: &str = "session.v1";
pub const SESSION_FLEET_V1: &str = "session.fleet.v1";
/// Reserved for ACP session operations. Filesystem discovery alone does not grant this capability.
pub const SESSION_ACP_V1: &str = "session.acp.v1";
/// Opt into ACP probe, option controls and typed permission cards; not a launch capability.
pub const ACP_SETTINGS_V1: &str = "acp.settings.v1";
/// Opt into the ACP workbench: harness command catalogs, ACP question cards, text-file
/// attachments, checkout changes, harness plans and `SessionState::acp_observation`.
/// Additive to `session.acp.v1` and `acp.settings.v1`; it negotiates client understanding
/// only. Each operation also requires the live host's `can` entry and private capability.
pub const ACP_WORKBENCH_V1: &str = "acp.workbench.v1";
/// The daemon can bind an ACP profile and native mode to a dispatched worker.
pub const ACP_WORKER_V1: &str = "worker.acp.v1";
/// Grants live state and its events, session parts, and session host operations whenever requested.
pub const SESSION_STATE_V1: &str = "session.state.v1";
/// The session topic carries the transcript's tail as ordered operations
/// (`SubDelta::Session::transcript`) in place of `live_text` and `live_thinking` events.
pub const SESSION_TRANSCRIPT_V1: &str = "session.transcript.v1";
/// Bounded read-only listing and file previews inside a session's dedicated checkout.
pub const SESSION_FILES_V1: &str = "session.files.v1";
/// Bounded fuzzy path search inside a session's dedicated checkout.
pub const SESSION_FILE_SEARCH_V1: &str = "session.file_search.v1";
/// Chunked reads of standalone HTML inside a session's dedicated checkout.
pub const SESSION_HTML_V1: &str = "session.html.v1";
/// Resolve a project file version and list, search or preview files at that exact source.
pub const VERSIONED_FILES_V1: &str = "files.versioned.v1";
pub const SYSTEM_V1: &str = "system.v1";
/// Opt into Runtime rows and category summaries in `system_review`.
pub const SYSTEM_RUNTIME_V1: &str = "system.runtime.v1";
/// Opt into entry point changes in `system_review`. With `system.runtime.v1`,
/// also opt into entries and per-container detector coverage in `system_runtime`.
pub const SYSTEM_ENTRIES_V1: &str = "system.entries.v1";
/// Generic repository diagram summaries, pinned evidence details, and stable-ID Impact rows.
pub const SYSTEM_LENSES_V2: &str = "system.lenses.v2";
/// Data model impact rows in `system_review`.
pub const SYSTEM_DATA_V1: &str = "system.data.v1";
/// Bounded artifact workflow recipes and per-element evidence through `detail.get`.
pub const ARTIFACT_DIAGRAM_V1: &str = "artifact.diagram.v1";
/// With `artifact.diagram.v1`: compare a recipe's evidence with a pinned later commit.
pub const ARTIFACT_DIAGRAM_COMPARE_V1: &str = "artifact.diagram.compare.v1";
/// Resolve task-text citations without their content (`DetailRef::Citation`).
pub const CITATIONS_V1: &str = "citations.v1";
/// The owner's Inbox through `detail.get` and Inbox counts on project rows.
pub const INBOX_V1: &str = "inbox.v1";
pub const REVIEW_V1: &str = "review.v1";
/// Live gate-attempt projections and bounded log reads through `detail.get`.
pub const GATE_ATTEMPT_V1: &str = "gate-attempt.v1";
pub const TIMELINE_V1: &str = "timeline.v1";
pub const USAGE_V1: &str = "usage.v1";
pub const AUTOMATION_V1: &str = "automation.v1";
pub const SETTINGS_V1: &str = "settings.v1";
pub const ASSISTANT_V1: &str = "assistant.v1";
/// Grants build operations and build rows whenever requested.
pub const BUILD_V1: &str = "build.v1";
pub const CLOSED_V1: &str = "closed.v1";
/// Insight › Documents reads (`DetailRef::Documents`, `DetailRef::Document`) and owner
/// curation through `Op::Document`.
pub const DOCUMENTS_V1: &str = "documents.v1";
/// Includes the complete JSON-RPC envelope, not only its result.
pub const APP_CONTROL_MAX: usize = 60 * 1024;
/// Maximum serialized body of a host session part, before the app RPC envelope.
pub const SESSION_PART_MAX: usize = 48 * 1024;
pub const CHANGES_LIMIT_MAX: u16 = 200;

/// Either capability grants access to the shared Assistant topic.
pub fn assistant_topic_enabled(caps: &[String]) -> bool {
    caps.iter()
        .any(|cap| matches!(cap.as_str(), ASSISTANT_V1 | BUILD_V1))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AppSessionRequest {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AppSession {
    pub device: DeviceInfo,
    pub seen: SeenCursor,
    pub server_time: String,
    /// True on the Unix socket or when the daemon's TCP peer is loopback, false otherwise.
    /// Describes the immediate connection, not client location or authority. Absent on older daemons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChangesQuery {
    pub before: Option<u64>,
    pub after: Option<u64>,
    pub limit: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChangesPage {
    #[schemars(with = "Vec<crate::schema_types::Event>")]
    pub events: Vec<Event>,
    pub head: u64,
    pub older: Option<u64>,
    pub seen: SeenCursor,
    /// Exact owner-relevant totals, independent of page size and history cursor.
    /// Unknown only when talking to an older daemon.
    #[serde(default)]
    pub total: Option<u64>,
    #[serde(default)]
    pub unseen: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SeenAdvance {
    pub through: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SeenCursor {
    pub through: u64,
    pub at: Option<String>,
}

/// A draft's routing metadata; the app sends what its New or Edit form currently holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RoutePreviewQuery {
    #[schemars(with = "crate::schema_types::RouteDraft")]
    pub draft: RouteDraft,
    /// Read the menu from this entry on: a previous reply's `labels_next`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels_from: Option<u32>,
}

/// What one `route.preview` reply's menu entries may take, leaving the CONTROL frame room for
/// the route and the envelope.
pub const ROUTE_PREVIEW_LABEL_BYTES: usize = 40 * 1024;
/// What a route's reason may take in one reply; a blocked route can name every label.
pub const ROUTE_PREVIEW_REASON_BYTES: usize = 8 * 1024;

/// The engine's decision for the draft under the current workspace config. A prediction,
/// never a record of a launch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RoutePreview {
    /// The workspace routing-label menu; absent when the workspace has not opted in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<Vec<crate::schema_types::RoutingMenuEntry>>")]
    pub labels: Option<Vec<RoutingMenuEntry>>,
    #[schemars(with = "crate::schema_types::WorkerRoutePreview")]
    pub route: WorkerRoutePreview,
    /// More of the menu follows from this entry; ask again with `labels_from`. Every reply
    /// carries the whole route.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels_next: Option<u32>,
    /// Identifies the whole menu this page belongs to; pages join only while it is the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub menu_revision: Option<String>,
}

impl RoutePreview {
    /// The route with one bounded page of `menu`, from entry `from`. A page always holds at
    /// least one entry; one too large alone keeps its label and a shortened description.
    pub fn page(menu: Option<Vec<RoutingMenuEntry>>, route: WorkerRoutePreview, from: u32) -> Self {
        let mut route = route;
        match &mut route {
            WorkerRoutePreview::Resolved { reason, .. }
            | WorkerRoutePreview::Blocked { reason } => {
                shorten(reason, ROUTE_PREVIEW_REASON_BYTES);
            }
        }
        let Some(menu) = menu else {
            return Self {
                labels: None,
                route,
                labels_next: None,
                menu_revision: None,
            };
        };
        let menu_revision = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            serde_json::to_vec(&menu)
                .unwrap_or_default()
                .hash(&mut hasher);
            Some(format!("{:016x}", hasher.finish()))
        };
        let budget = ROUTE_PREVIEW_LABEL_BYTES.saturating_sub(json_bytes(&route));
        let (mut used, mut labels, mut labels_next) = (0, Vec::new(), None);
        for (index, mut entry) in menu.into_iter().enumerate().skip(from as usize) {
            let mut bytes = json_bytes(&entry) + 1;
            if labels.is_empty() && bytes > budget {
                // Workspace config keeps each entry within `ROUTING_ENTRY_BYTES`, which fits a
                // page; only an unvalidated one reaches here. Its label and aliases are exact
                // tags and are never shortened; only its prose is.
                shorten(&mut entry.description, budget / 4);
                bytes = json_bytes(&entry) + 1;
            }
            if !labels.is_empty() && used + bytes > budget {
                labels_next = u32::try_from(index).ok();
                break;
            }
            used += bytes;
            labels.push(entry);
        }
        Self {
            labels: Some(labels),
            route,
            labels_next,
            menu_revision,
        }
    }
}

/// Cut `text` to at most `bytes` bytes, at most doubled by JSON escapes, marking the cut.
fn shorten(text: &mut String, bytes: usize) {
    let room = bytes / 2;
    if text.len() <= room {
        return;
    }
    let mut end = room.saturating_sub('…'.len_utf8());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push('…');
}

fn json_bytes<T: Serialize>(value: &T) -> usize {
    serde_json::to_vec(value).map_or(usize::MAX / 2, |bytes| bytes.len())
}

#[cfg(test)]
mod route_preview_tests {
    use super::*;

    /// A valid menu larger than one CONTROL frame lost the form's menu and prediction to a
    /// transport error; it must page within the frame, each page with the route.
    #[test]
    fn a_menu_larger_than_a_frame_pages_with_the_route_on_every_page() {
        let menu: Vec<_> = (0..11)
            .map(|n| RoutingMenuEntry {
                label: format!("l{n}"),
                description: "d".repeat(5994),
                aliases: vec![],
            })
            .collect();
        let route = WorkerRoutePreview::Resolved {
            profile: "pi-opus".into(),
            label: Some("l3".into()),
            reason: "matched routing[0]".into(),
        };
        let (mut read, mut from, mut pages) = (Vec::new(), Some(0), 0);
        while let Some(at) = from {
            let page = RoutePreview::page(Some(menu.clone()), route.clone(), at);
            assert_eq!(page.route, route);
            let reply = serde_json::to_vec(&page).unwrap().len();
            assert!(reply + 1024 <= APP_CONTROL_MAX, "{reply}");
            read.extend(page.labels.unwrap());
            from = page.labels_next;
            pages += 1;
        }
        assert!(pages > 1);
        assert_eq!(read, menu);

        // The largest entry workspace config accepts, beside a blocked reason naming every
        // label, still fits one frame with its label and aliases exact.
        let largest = RoutingMenuEntry {
            label: "ui".into(),
            description: String::new(),
            aliases: vec!["UI".into()],
        };
        let room = corral_types::ROUTING_ENTRY_BYTES - serde_json::to_vec(&largest).unwrap().len();
        let largest = RoutingMenuEntry {
            description: "\"".repeat(room / 2),
            ..largest
        };
        let blocked = WorkerRoutePreview::Resolved {
            profile: "p".repeat(corral_types::PROFILE_NAME_BYTES),
            label: Some("ui".into()),
            reason: "\"".repeat(200_000),
        };
        let page = RoutePreview::page(Some(vec![largest.clone()]), blocked, 0);
        let reply = serde_json::to_vec(&page).unwrap().len();
        assert!(reply + 1024 <= APP_CONTROL_MAX, "{reply}");
        assert_eq!(page.labels, Some(vec![largest]));
    }
}
