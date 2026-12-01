//! Settings: the workspace configuration and its editor, this daemon, devices and pairing,
//! push, and this device's connection.

pub mod acp;
pub mod acp_choices;
pub mod attention;
pub mod automation;
pub mod configs;
pub mod connect;
pub mod document;
pub mod editor;
mod edits;
pub mod extensions;
pub mod form;
pub mod harnesses;
pub mod inherit;
pub mod kinds;
pub mod labels;
pub mod live;
pub mod live_check;
pub mod pi_hosted_tool_models;
pub mod pi_hosted_tools;
pub mod profiles;
pub mod push;
pub mod qr;
pub mod resolved;
pub mod route_preview;
pub mod routing;
pub mod save_review;
pub mod schedule;
pub mod search;
pub mod skills;
pub mod used_by;
pub mod who_runs;

pub use edits::{Edits, Pending, device_slot};
pub use live::daemon_connection_details;

/// Device-local pending edits; notification preferences come from the daemon's push model.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct State {
    pub ids: crate::model::id::IdSupply,
    pub edits: Edits,
    /// `corral.toml` and its unsaved draft.
    pub config: editor::Editor,
    pub acp_probe: acp::Probe,
    pub skills: skills::Editors,
    pub skill_fixture: skills::Fixture,
    /// Agents › Task routing's tester: its sample task and the draft's last route preview.
    pub route_tester: route_preview::Tester,
    /// The live check of the configuration draft (`config.check`).
    pub live_check: live_check::Check,
}
