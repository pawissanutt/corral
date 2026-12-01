//! Settings › Agents › Who runs what: one row per job and the profile it uses. For now its title
//! and what it will hold.

use nsh_core::prelude::*;

use super::parts::{cell, frame};
use crate::state::AppState;
use crate::ui::tokens::Token;

/// What the page will hold, until it does.
const LEDE: &str = "Which profile each job uses (Ask and Chat, Build, terminal sessions, task workers and Build review), in the order the engine resolves it, will show here.";

/// The part's page, under Agents' sub-tabs and over the Workspace sections' save bar.
pub fn page(app: AppState) -> AnyElement {
    frame(
        app,
        "Who runs what",
        12.0,
        vec![cell(app, LEDE, Token::Ink3, false).into_element()],
    )
}
