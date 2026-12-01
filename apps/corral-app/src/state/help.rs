//! Settings › Help's actions: opening the section, searching and reading the guides. They
//! change only this device's view; nothing is asked of corrald.

use super::AppState;
use crate::model::help::FIELD;
use crate::model::{Destination, Form, SettingsSection};

impl AppState {
    /// Opens Help at its list, the search field taking the keys.
    pub fn open_help(&self) {
        self.go_settings(SettingsSection::Help);
        self.focus_to.set(Some(FIELD));
    }

    /// Opens a section of the built-in guides from the Help page.
    pub fn open_guide(&self, id: &str) {
        self.help.update(|state| state.open(id));
    }

    /// Searches the guides for `query`.
    pub fn search_guides(&self, query: &str) {
        self.help.update(|state| state.search(query));
    }

    /// Tracked: whether Help is the page in view, with nothing over it (on the phone, the
    /// section its stack has open).
    pub fn help_shown(&self) -> bool {
        let on_help = self.nav.with(|nav| {
            nav.destination == Destination::Settings
                && nav.pages.is_empty()
                && nav.settings == SettingsSection::Help
        });
        if self.form == Form::Phone {
            return on_help && self.phone_section.get() == Some(SettingsSection::Help);
        }
        on_help
    }

    /// Back from the section read: to the one before it, or to the list; whether it went.
    pub fn help_back(&self) -> bool {
        let mut went = false;
        self.help.update(|state| went = state.back());
        went
    }
}
