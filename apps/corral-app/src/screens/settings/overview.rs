//! Settings › Overview: the landing page of the Workspace sections. Needs attention (each line a
//! severity mark, by shape as well as colour, the fact, and one button that opens its field or
//! section; "Nothing needs you" when empty), then Who runs what read-only with Edit in Agents,
//! then this workspace's facts (projects, running limit, enrolled devices, the daemon's host and
//! version). Everything is read from the Workspace draft and corrald's settings snapshot.
//! IDs: `attention-<n>`, `btn-attention-<n>`, `attention-none`, `overview-facts`, and Who runs
//! what's (`who-<job>`, `btn-who-edit`).

use nsh_core::prelude::*;

use super::parts::{first_heading, frame, space};
use crate::state::AppState;
use crate::ui::kit::text::h3;

mod attention;
mod facts;

/// The page, scrolled by its caller over the Workspace sections' save bar.
pub fn page(app: AppState) -> AnyElement {
    frame(
        app,
        "Overview",
        12.0,
        vec![
            // The draft's notices, over the save bar's section as on every Workspace page.
            super::config::notices::notices(app),
            first_heading(app, "Needs attention", None),
            attention::block(app),
            space(app, 16.0),
            h3(app, "Who runs what", None),
            super::who_runs::summary(app),
            space(app, 16.0),
            h3(app, "This workspace", None),
            facts::block(app),
        ],
    )
}
