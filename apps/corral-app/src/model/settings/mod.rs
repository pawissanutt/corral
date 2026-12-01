//! Settings: the workspace configuration and its editor, this daemon, devices and pairing,
//! push, and this device's connection.

pub mod acp;
pub mod acp_choices;
pub mod automation;
pub mod connect;
pub mod document;
pub mod editor;
mod edits;
pub mod extensions;
pub mod form;
pub mod harnesses;
pub mod inherit;
pub mod kinds;
pub mod live;
pub mod pi_app_startup;
pub mod pi_hosted_tool_models;
pub mod pi_hosted_tools;
pub mod profiles;
pub mod push;
pub mod qr;
pub mod routing;
pub mod skills;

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
    /// The `[configs.<name>]` the per-config panels (skills, hosted tools) act on; empty
    /// until one is chosen, which corrald refuses.
    pub agent_config: String,
}
