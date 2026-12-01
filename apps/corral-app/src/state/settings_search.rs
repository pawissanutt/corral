//! Settings search on every form: the query, the highlighted hit and where the keyboard goes.
//! Desktop and web search from the field atop the sidebar's Settings sections (`/` focuses it
//! while Settings shows); a terminal, or a desktop whose sidebar is folded, shows the search in
//! the page's place; the phone searches from the row atop its Settings list. The palette's
//! Setting… opens the same search. A hit opens its field's page and focuses the field
//! (`Editor::show_config`, or the field's section and the editor's `focus_path` for a key the
//! form does not locate), or a section; the field opened is the one the address names
//! (`Place::Field`) while its page shows.

use nsh_core::prelude::*;

use super::AppState;
use crate::model::address::{Place, field_page};
use crate::model::commands::menu_step;
use crate::model::settings::document::{self, Path};
use crate::model::settings::form;
use crate::model::settings::labels::Home;
use crate::model::settings::search::{self, Hit};
use crate::model::{Destination, Form, Overlay};

/// The search's state, shared by every form's field and hits.
#[derive(Clone, Copy)]
pub struct Search {
    pub query: Signal<String>,
    /// The highlighted hit, which Enter opens.
    pub at: Signal<usize>,
    /// The search shows in the page's place: a terminal, a folded sidebar.
    pub open: Signal<bool>,
    /// The search field has the keyboard focus, so ↑ ↓, Enter and Escape act on the hits.
    pub typing: Signal<bool>,
    /// The search field takes the keyboard focus once it shows.
    pub summoned: Signal<bool>,
    /// The field a link or a hit opened: the address names it while its page shows.
    pub linked: Signal<Option<Path>>,
}

impl Search {
    /// A field the page was opened at is the one its address names.
    pub(super) fn new(launch: Option<&Place>) -> Self {
        Self {
            query: signal(String::new()),
            at: signal(0),
            open: signal(false),
            typing: signal(false),
            summoned: signal(false),
            linked: signal(match launch {
                Some(Place::Field(key)) => Some(key.clone()),
                _ => None,
            }),
        }
    }
}

impl AppState {
    /// Tracked: the hits for the query, over the draft once corrald has served the file;
    /// without it only the sections that do not edit the file.
    pub fn settings_hits(&self) -> Vec<Hit> {
        let query = self.settings_search.query.get();
        if query.trim().is_empty() {
            return Vec::new();
        }
        let text = if self.daemon() {
            self.settings
                .with(|state| state.config.saved.is_some().then(|| state.config.view()))
        } else {
            None
        };
        let view = text.and_then(|text| document::parse(&text).ok());
        search::hits(view.as_ref(), &query)
    }

    /// Takes the typed query; the first hit is highlighted again.
    pub fn search_settings(&self, query: String) {
        // From a section that never read the file (General, Devices) its fields are searched
        // too: corrald is asked for it once.
        if untracked(|| self.daemon()) {
            self.act(self.settings, |state, _| state.open_config());
        }
        let search = self.settings_search;
        batch(|| {
            search.query.set(query);
            search.at.set(0);
        });
    }

    /// Moves the highlight (`up`, `down`, `home`, `end`), around the ends.
    pub fn walk_settings_hits(&self, key: &str) {
        let len = untracked(|| self.settings_hits().len());
        let at = self.settings_search.at.get_untracked();
        if let Some(next) = menu_step(key, at, len) {
            self.settings_search.at.set(next);
        }
    }

    /// Opens the highlighted hit.
    pub fn open_settings_hit(&self) {
        let at = self.settings_search.at.get_untracked();
        let hit = untracked(|| self.settings_hits()).into_iter().nth(at);
        if let Some(hit) = hit {
            self.open_setting(hit.home, hit.key);
        }
    }

    /// Opens a hit: its field's page with the field focused, or its section.
    pub fn open_setting(&self, home: Home, key: Path) {
        self.close_settings_search();
        if key.0.is_empty() {
            let (section, part) = home.place();
            self.change(|nav| nav.go_settings_at(section, part));
            return;
        }
        self.open_field(key);
    }

    /// Shows the page a field is on and focuses the field once it shows.
    pub(super) fn open_field(&self, key: Path) {
        if form::locate(&key).is_some() {
            let shown = key.clone();
            self.act(self.settings, move |state, _| state.show_config(&shown));
        } else {
            // The navigation first: moving to another part drops the focus asked before it.
            if let (Place::Settings(section, part), _) = field_page(&key) {
                self.change(|nav| nav.go_settings_at(section, part));
            }
            let asked = key.clone();
            self.act(self.settings, move |state, _| {
                state.config.focus_path = Some(asked);
                Vec::new()
            });
        }
        self.settings_search.linked.set(Some(key));
    }

    /// Opens the search in Settings: the sidebar's field takes the keys on a desktop whose
    /// sidebar is unfolded and the root's row on the phone; elsewhere the search shows in the
    /// page's place.
    pub fn open_settings_search(&self) {
        if self
            .nav
            .with_untracked(|nav| nav.destination != Destination::Settings || !nav.pages.is_empty())
        {
            self.change(|nav| nav.go(Destination::Settings));
        }
        let inline = match self.form {
            Form::Desktop => !untracked(|| crate::shell::sidebar_collapsed(*self)),
            Form::Phone => true,
            Form::Terminal => false,
        };
        let search = self.settings_search;
        batch(|| {
            search.open.set(!inline);
            search.summoned.set(true);
        });
    }

    /// Clears the query and closes the search shown in the page's place.
    pub fn close_settings_search(&self) {
        let search = self.settings_search;
        batch(|| {
            search.query.set(String::new());
            search.at.set(0);
            search.open.set(false);
        });
    }

    /// `/` while Settings shows with nothing over it opens its search; whether it did.
    pub(super) fn settings_search_key(&self) -> bool {
        let here = self.nav.with_untracked(|nav| {
            nav.destination == Destination::Settings
                && nav.pages.is_empty()
                && !nav.is_open(Overlay::Ask)
        });
        if !here || self.form == Form::Phone || untracked(|| self.overlay_blocks_page_keys()) {
            return false;
        }
        self.open_settings_search();
        true
    }

    /// Tracked: the field the address names in place of `page`, the one a link or a hit
    /// opened, while `page` shows it (a listing part at its entry).
    pub(super) fn linked_field(&self, page: &Place) -> Option<Place> {
        let key = self.settings_search.linked.get()?;
        let (shown, entry) = field_page(&key);
        if shown != *page {
            return None;
        }
        if let Some((part, name)) = entry
            && self
                .settings
                .with(|state| state.config.chosen.get(&part) != Some(&name))
        {
            return None;
        }
        Some(Place::Field(key))
    }
}
