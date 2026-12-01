//! Overview's This workspace: what the draft registers and limits, and what corrald reports of
//! its devices and itself.

use nsh_core::prelude::*;
use toml_edit::DocumentMut;

use super::super::live_sections::facts;
use crate::model::daemon::Feed;
use crate::model::settings::document::{self, Path};
use crate::model::settings::live::Fact;
use crate::state::AppState;

/// The facts table, `overview-facts`.
pub(super) fn block(app: AppState) -> AnyElement {
    let rows = computed(move || {
        app.settings.with(|state| {
            let doc = state
                .config
                .saved
                .as_ref()
                .and_then(|_| document::parse(&state.config.view()).ok());
            app.feed.with(|feed| workspace(doc.as_ref(), feed))
        })
    });
    view()
        .test_id("overview-facts")
        .min_w(px(0.0))
        .child(dynamic(move || {
            let rows = rows.get();
            untracked(move || facts(app, rows))
        }))
        .into_element()
}

/// Projects and the running limit from the draft (none until it is read), devices and the
/// daemon from corrald's snapshot and health.
fn workspace(doc: Option<&DocumentMut>, feed: &Feed) -> Vec<Fact> {
    let settings = feed.settings.as_ref();
    let mut rows = Vec::new();
    if let Some(doc) = doc {
        let projects = document::names(doc, "projects");
        rows.push((
            "Projects",
            match projects.len() {
                0 => "none registered".to_owned(),
                n => format!("{n} · {}", projects.join(", ")),
            },
        ));
        let built_in = settings
            .and_then(|settings| settings.built_in_defaults.as_ref())
            .and_then(|defaults| defaults.get("limits")?.get("running")?.as_u64());
        let running = document::get(doc, &Path::of(&["limits", "running"]))
            .and_then(|item| item.as_value())
            .map(document::shown)
            .or_else(|| built_in.map(|limit| format!("{limit} (built-in)")))
            .unwrap_or_else(|| "not reported".into());
        rows.push(("Running limit", running));
    }
    if let Some(settings) = settings {
        let enrolled = settings
            .devices
            .iter()
            .filter(|device| device.revoked_at.is_none())
            .count();
        let noun = if enrolled == 1 { "device" } else { "devices" };
        rows.push(("Devices", format!("{enrolled} {noun} enrolled")));
    }
    let host = settings.and_then(|settings| settings.hostname.as_deref());
    let version = feed.health.as_ref().map(|health| health.version.as_str());
    let daemon = match (host, version) {
        (Some(host), Some(version)) => format!("{host} · {version}"),
        (Some(host), None) => host.to_owned(),
        (None, Some(version)) => version.to_owned(),
        (None, None) => "not reported".to_owned(),
    };
    rows.push(("Daemon", daemon));
    rows
}
