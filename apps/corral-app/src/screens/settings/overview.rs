//! Settings › Overview: the landing page of the Workspace sections. For now its title and what
//! it will hold; what needs attention, who runs what and this workspace's facts follow.

use nsh_core::prelude::*;

use super::parts::{cell, frame};
use crate::state::AppState;
use crate::ui::tokens::Token;

/// What the page will hold, until it does.
const LEDE: &str =
    "What needs your attention, who runs what, and this workspace at a glance will show here.";

/// The page, scrolled by its caller over the Workspace sections' save bar.
pub fn page(app: AppState) -> AnyElement {
    frame(
        app,
        "Overview",
        12.0,
        vec![cell(app, LEDE, Token::Ink3, false).into_element()],
    )
}
