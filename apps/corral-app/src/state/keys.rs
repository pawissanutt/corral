//! Key routing on desktop and in a terminal. The global keys (the places, Ask, the palette) are
//! bound for the app's life. A place's list keys (moves, Enter, the inspector's `i`, More's
//! `.`) are bound only while its list has the keyboard focus, or nothing has: a focused control
//! keeps Tab, Enter, Space and the arrows, as the platform gives them to it. While a session
//! page is on top its views' bare keys (`session::keys`, those that are not chords) come first,
//! and only while no field is edited; a place's letter does not leave the page. The domain
//! reducers stay pure; this layer routes a key to the one serving it.

use std::collections::BTreeSet;

use nsh_core::keymap::When;
use nsh_core::prelude::*;

use super::AppState;
use crate::model::list::{self, ListKey};
use crate::model::projects::WorkspaceMode;
use crate::model::session::{self, Cx, Facts, Focus, KeyAction};
use crate::model::{
    DataState, Destination, Effect, Form, Live, Overlay, commands, home, nav, tasks, work,
};

/// The Agents switcher's chord on every form (Ctrl+G, ⌘G on a Mac).
const AGENTS_CHORD: &str = "mod+g";

/// Where the keyboard focus is, as far as key routing needs it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct KeyFocus {
    /// A view or a field has the keyboard focus (within `AppState::focus_root`).
    anywhere: bool,
    /// The focus is within the destination's list (`AppState::list_keys`).
    list: bool,
}

impl KeyFocus {
    /// List keys act on the list it is in, or on the page while no control has the focus.
    fn takes_list_keys(self) -> bool {
        !self.anywhere || self.list
    }
}

/// NSH names a shifted character by its unshifted key: `?` is Shift+/ and a reducer's capital
/// (Sessions' `N`, a session view's `N`) is Shift+letter (a bare "J" would
/// bind `j`).
fn stroke(key: &str) -> String {
    match key {
        "?" => "shift+/".to_owned(),
        key if key.len() == 1 && key.bytes().all(|byte| byte.is_ascii_uppercase()) => {
            format!("shift+{}", key.to_ascii_lowercase())
        }
        key => key.to_owned(),
    }
}

/// The bare keys a session view declares (`j`, `r`, `enter`, `down`): its letters and its moves.
fn session_view_keys(form: crate::model::Form) -> impl Iterator<Item = &'static str> {
    let web = cfg!(target_arch = "wasm32");
    session::bound(form, web)
        .into_iter()
        .filter(|binding| binding.action == KeyAction::Part && !binding.typing())
        .map(|binding| binding.key)
}

/// One character (`j`, `N`, `?`): a key no focused control uses for itself.
fn is_letter(key: &str) -> bool {
    key.chars().count() == 1
}

impl AppState {
    /// The control `handle` takes the keyboard focus whenever a direct key names its test id
    /// (`Effect::Focus`), once it has laid out.
    pub fn focus_when_asked(self, id: &'static str, handle: ElementRef) {
        let focus_to = self.focus_to;
        effect(move || {
            if focus_to.get() == Some(id) {
                untracked(|| focus_to.set(None));
                after_answer(move || handle.focus());
            }
        });
    }

    pub(super) fn bind_keys(self) {
        let typing = KeyOptions {
            when: When::NotEditing,
            ..KeyOptions::default()
        };
        let anywhere = KeyOptions {
            when: When::Always,
            ..KeyOptions::default()
        };
        self.watch_key_focus();
        let mut keys: BTreeSet<&'static str> = ["/", "?"].into_iter().collect();
        keys.extend(nav::PLACE_KEYS);
        for &key in &keys {
            on_key_with(&stroke(key), typing, move |_| self.press_key(key));
        }
        // A session view's letters the global set does not bind already: they answer only while
        // a session page is on top, then fall back to the destination's list.
        let views: BTreeSet<&'static str> = session_view_keys(self.form)
            .filter(|key| is_letter(key) && !keys.contains(key))
            .collect();
        for &key in &views {
            on_key_with(&stroke(key), typing, move |_| {
                if !self.press_session(key) && untracked(|| self.list_keys_now().contains(&key)) {
                    self.press_key(key);
                }
            });
        }
        // Bound again whenever the focus or the page changes what the list keys reach; each run
        // drops the bindings of the one before.
        let list = computed(move || self.list_keys_now());
        let taken = keys.clone();
        let letters = views.clone();
        effect(move || {
            for &key in list.get() {
                // Destination/list collisions share one router, never two active bindings.
                if !taken.contains(key) && !letters.contains(key) {
                    on_key_with(&stroke(key), typing, move |_| self.press_key(key));
                }
            }
        });
        // A session view's moves and Enter, as a list's: only while the view has the keys and
        // no control has the focus, which keeps its own Enter and arrows.
        let moves = computed(move || self.session_moves_now());
        effect(move || {
            let listed = list.get();
            for key in moves.get() {
                if !keys.contains(key) && !views.contains(key) && !listed.contains(&key) {
                    on_key_with(&stroke(key), typing, move |_| {
                        self.press_session(key);
                    });
                }
            }
        });
        on_key_with("mod+k", anywhere, move |_| self.toggle_palette());
        // From a field too: the chord never types into it, and closes the switcher it opened.
        on_key_with(AGENTS_CHORD, anywhere, move |_| self.toggle_agents());
        // Over a profile shown alone, Escape returns to the profile list rather than leaving
        // Configuration; whatever stands over the page closes first.
        on_key_with("escape", anywhere, move |_| {
            if !self.escape_profile() {
                self.close_newest();
            }
        });
        on_key_with("mod+b", typing, move |_| self.toggle_sidebar());
        // The side pane, from a field too: the chord never types.
        if crate::model::dock::supported(self.form) {
            on_key_with(crate::model::dock::CHORD, anywhere, move |_| {
                self.toggle_pane()
            });
        }
        // The System map's filter is no Tab stop in a terminal: F3 brings the keyboard to it from
        // any control of the page, as it does to a session's path filter. The browser keeps F3.
        if !cfg!(target_arch = "wasm32") {
            on_key_with("f3", typing, move |_| self.focus_system_filter());
        }
        // Save the configuration draft from any of its fields, as the save bar's Save does.
        on_key_with("mod+s", anywhere, move |_| {
            if self.nav.with_untracked(super::config::on_config) {
                self.save_config();
            }
        });
        // On a session page the session's model picker; elsewhere the next profile for Ask.
        on_key_with("mod+shift+m", anywhere, move |_| {
            if self.data.get_untracked() == DataState::Disconnected {
                return;
            }
            if self.press_session("mod+shift+m") {
                return;
            }
            let top = self.nav.with_untracked(|nav| nav.live().cloned());
            let ask_open = self.nav.with_untracked(|nav| nav.is_open(Overlay::Ask));
            let quick =
                !matches!(&top, Some(Live::Session(id)) if !ask_open && id.starts_with("A-"));
            self.reduce(self.session, move |state, feed, _, _| {
                let ask = crate::model::assistant::QUICK;
                if !quick || !session::start_offered(feed, ask) {
                    return Vec::new();
                }
                let next = session::PickerAction::NextModel {
                    session: crate::model::Id::from(ask),
                    delta: 1,
                };
                state.act(session::Action::Picker(next), feed)
            });
            self.reduce(self.assistant, |state, feed, _, env| {
                state.cycle_model_live(top.as_ref(), ask_open, feed, env)
            });
        });
    }

    /// F3: a session page's own filter, or the System map's while that page is in view with
    /// nothing standing over it.
    fn focus_system_filter(&self) {
        if self.press_session("f3") {
            return;
        }
        let clear = !untracked(|| self.sheet_open())
            && self.nav.with_untracked(|nav| nav.live().is_none())
            && !untracked(|| self.overlay_blocks_page_keys())
            && self.work.with_untracked(|state| state.menu.is_none())
            && self.menus.get_untracked() == 0
            && matches!(
                self.nav.with_untracked(|nav| nav.destination),
                Destination::Structure
                    | Destination::Runtime
                    | Destination::Data
                    | Destination::Documents
            );
        if clear && self.on_documents() {
            self.run(vec![Effect::Focus(crate::model::documents::SEARCH_FIELD)]);
        } else if clear {
            self.run(vec![Effect::Focus(crate::model::system::FILTER_FIELD)]);
        }
    }

    /// Runs `key` on the session page on top, when one is and the key does something there
    /// now; whether it did. Nothing runs while a sheet, an overlay or a menu stands over it.
    fn press_session(&self, key: &str) -> bool {
        if untracked(|| self.sheet_open())
            || untracked(|| self.overlay_blocks_page_keys())
            || self.menus.get_untracked() > 0
        {
            return false;
        }
        let Some(Live::Session(id)) = self.nav.with_untracked(|nav| nav.live().cloned()) else {
            return false;
        };
        let env = untracked(|| self.env());
        let web = cfg!(target_arch = "wasm32");
        let action = self.feed.with_untracked(|feed| {
            self.session.with_untracked(|state| {
                let facts = Facts::of(feed, &id);
                let cx = Cx::new(feed, state.ui(id.as_str()), &id, env, &facts);
                session::press(key, &cx, web)
            })
        });
        let Some(action) = action else {
            return false;
        };
        self.reduce(self.session, |state, feed, _, _| state.act(action, feed));
        true
    }

    /// Untracked: whether Insight › Documents is in view with no page over it.
    fn on_documents(&self) -> bool {
        self.nav
            .with_untracked(|nav| nav.destination == Destination::Documents && nav.live().is_none())
    }

    /// Whether a session page is on top.
    fn on_session(&self) -> bool {
        self.nav
            .with_untracked(|nav| matches!(nav.live(), Some(Live::Session(_))))
    }

    /// Tracked: the session view's moves and Enter to bind now: none unless a session page is
    /// on top with a view (not the composer) holding its keys, no control has the focus, and no
    /// sheet, overlay or menu stands over it.
    fn session_moves_now(&self) -> Vec<&'static str> {
        if !self.key_focus.get().takes_list_keys()
            || self.sheet_open()
            || self.overlay_blocks_page_keys()
            || self.menus.get() > 0
        {
            return Vec::new();
        }
        let Some(Live::Session(id)) = self.nav.with(|nav| nav.live().cloned()) else {
            return Vec::new();
        };
        if self
            .session
            .with(|state| state.ui(id.as_str()).focus == Focus::Composer)
        {
            return Vec::new();
        }
        let moves: BTreeSet<&'static str> = session_view_keys(self.form)
            .filter(|key| !is_letter(key))
            .collect();
        moves.into_iter().collect()
    }

    /// The phone's hardware keyboard has the palette and Agents chords, and Escape in Impact.
    /// Letter and list keys stay unbound; the phone has no key line naming them.
    pub(super) fn bind_phone_keys(self) {
        let anywhere = KeyOptions {
            when: When::Always,
            ..KeyOptions::default()
        };
        on_key_with("mod+k", anywhere, move |_| self.toggle_palette());
        on_key_with(AGENTS_CHORD, anywhere, move |_| self.toggle_agents());
        on_key_with("escape", anywhere, move |_| {
            if self.on_impact_view() || self.gate_open.with_untracked(Option::is_some) {
                self.close_newest();
            } else if self.nav.with_untracked(|nav| nav.file().is_some()) {
                // Whatever stands over the file (the palette, the switcher) closes first.
                self.close_newest();
            }
        });
    }

    fn toggle_palette(self) {
        if self.is_open(Overlay::Palette) {
            self.close(Overlay::Palette);
        } else {
            self.open_palette();
        }
    }

    /// Follows the keyboard focus coming into and leaving the app and the destination's list.
    fn watch_key_focus(self) {
        let focus = self.key_focus;
        self.focus_root
            .on_focus_in(move || focus.update(|at| at.anywhere = true));
        self.focus_root
            .on_focus_out(move || focus.update(|at| at.anywhere = false));
        self.list_keys
            .on_focus_in(move || focus.update(|at| at.list = true));
        self.list_keys
            .on_focus_out(move || focus.update(|at| at.list = false));
    }

    /// Tracked: the list keys to bind now. None while a sheet, an overlay or a menu is up (its
    /// own items take the arrows and Enter: a menu the pointer opened takes Down into its first
    /// item), while a control outside the list has the focus, or without a connection.
    fn list_keys_now(&self) -> &'static [&'static str] {
        if !self.key_focus.get().takes_list_keys()
            || self.sheet_open()
            || self.overlay_blocks_page_keys()
            || self.work.with(|state| state.menu.is_some())
            || self.menus.get() > 0
        {
            return &[];
        }
        let destination = self.destination();
        // The assistant-only landing in Home's place is not a list.
        if self.workspace_mode() == WorkspaceMode::AssistantOnly && destination == Destination::Home
        {
            return &[];
        }
        // The desktop board's keys walk the Needs you cards: none while they are off the board
        // or under Customize's veil.
        if destination == Destination::Home
            && self.form == crate::model::Form::Desktop
            && self.nav.with(|nav| nav.live().is_none())
            && !self.board.cards_take_keys()
        {
            return &[];
        }
        match self.data.get() {
            DataState::Daemon | DataState::Fixture => {
                let keys = self
                    .nav
                    .with(|nav| commands::list_keys_live(destination, nav.live()));
                let focus = self
                    .key_focus
                    .get()
                    .anywhere
                    .then(|| self.focused_row.get());
                // The selected row as the focused one is named: its test id.
                let selected = match destination {
                    Destination::Sessions => self.nav.with(|nav| {
                        nav.selection
                            .session
                            .as_ref()
                            .map(|session| list::row_id(&Live::Session(session.clone())))
                    }),
                    Destination::Home => self.home.with(|state| state.selected.clone()).map(|id| {
                        self.feed
                            .with(|feed| list::row_id(&home::live_of(feed, &id)))
                    }),
                    _ => self.nav.with(|nav| {
                        nav.selection
                            .task
                            .as_ref()
                            .map(|task| list::row_id(&Live::Task(task.clone())))
                    }),
                };
                commands::with_focus(
                    keys,
                    focus.as_ref().map(|row| row.as_deref()),
                    selected.as_deref(),
                )
            }
            DataState::Disconnected => &[],
        }
    }

    pub(crate) fn overlay_blocks_page_keys(&self) -> bool {
        // A pane set aside stands neither over the page nor in the keyboard's way.
        let aside = self.pane_aside();
        if !aside
            && self.shown_dock().is_some()
            && (self.pane.focused.get()
                || self.pane.placement() == crate::model::pane::Placement::Over)
        {
            return true;
        }
        self.nav.with(|nav| {
            nav.blocks_page_keys(
                self.form == Form::Desktop
                    && (aside
                        || matches!(
                            self.pane.placement(),
                            crate::model::pane::Placement::Beside { .. }
                        ))
                    && !self.pane.focused.get(),
            )
        })
    }

    fn press_key(&self, key: &str) {
        if untracked(|| self.sheet_open())
            || untracked(|| self.overlay_blocks_page_keys())
            || self.work.with_untracked(|state| state.menu.is_some())
            || self.menus.get_untracked() > 0
        {
            return;
        }
        if self.press_session(key) {
            return;
        }
        match key {
            // In Settings `/` searches the settings instead of opening Ask.
            "/" if self.settings_search_key() => return,
            // Home docks Ask's composer at its foot: there `/` goes to that field.
            "/" if self.home_docks_composer() => {
                self.focus_to
                    .set(Some(crate::model::assistant::COMPOSER_FIELD));
                return;
            }
            "/" => {
                self.open_ask();
                return;
            }
            "?" => {
                self.open_palette();
                return;
            }
            _ => {}
        }
        // Without a connection no place is served, so only the place keys answer. A key the
        // list in view takes for itself (a page's own letter) never also leaves the page.
        let effects = match self.data.get_untracked() {
            DataState::Daemon | DataState::Fixture => self.key_live(key),
            DataState::Disconnected => None,
        };
        if let Some(effects) = effects {
            self.run(effects);
        } else if !self.on_session()
            && let Some(key) = key.chars().next().filter(|_| key.chars().count() == 1)
            && let Some(destination) = self.nav.with_untracked(|nav| nav.key_page(key))
        {
            self.go(destination);
        }
    }

    /// Routes a list key to the place in view, or to the page on top, with the feed and the
    /// selection; none for a key the place does not take.
    fn key_live(&self, key: &str) -> Option<Vec<Effect>> {
        if !untracked(|| self.list_keys_now().contains(&key)) {
            return None;
        }
        let destination = self.nav.with_untracked(|nav| nav.destination);
        if untracked(|| self.available(destination)) != crate::model::Availability::Ready {
            return None;
        }
        let (top, selection) = self
            .nav
            .with_untracked(|nav| (nav.live().cloned(), nav.selection.clone()));
        let scope = untracked(|| self.project_scope());
        match (destination, top) {
            // A task's page: `.` opens its More menu.
            (_, Some(Live::Task(id) | Live::Plan(id) | Live::Review(id))) => {
                Some(match tasks::page_tab(key) {
                    Some(tab) => {
                        self.set_task_tab(tab);
                        Vec::new()
                    }
                    None => vec![Effect::VerbMenu(work::Record::Task(id))],
                })
            }
            // A session's page: `.` opens its More menu.
            (_, Some(Live::Session(id))) => Some(vec![Effect::VerbMenu(work::Record::Session(id))]),
            (Destination::Sessions, None) => {
                if key == "N" {
                    self.agents.update(|state| state.start.open = true);
                    return Some(Vec::new());
                }
                let order =
                    untracked(|| list::order(&crate::screens::sessions::listing(*self).sections));
                let selected = list::settled(&order, selection.session.as_ref());
                Some(match list::key(key, &order, selected.as_ref())? {
                    ListKey::Select(id) => vec![Effect::Select(Live::Session(id))],
                    ListKey::Open(id) => vec![Effect::OpenLive(Live::Session(id))],
                    ListKey::More(id) => vec![Effect::VerbMenu(work::Record::Session(id))],
                    ListKey::Inspector => {
                        self.toggle_inspector();
                        Vec::new()
                    }
                })
            }
            (Destination::Tasks, None) => {
                let order = self.feed.with_untracked(|feed| {
                    self.tasks
                        .with_untracked(|state| list::order(&tasks::sections(feed, &scope, state)))
                });
                let selected = tasks::settle_selection(&order, selection.task.as_ref());
                Some(match list::key(key, &order, selected.as_ref())? {
                    ListKey::Select(id) => vec![Effect::Select(Live::Task(id))],
                    ListKey::Open(id) => vec![Effect::OpenLive(Live::Task(tasks::task_of(&id)))],
                    ListKey::More(id) => {
                        vec![Effect::VerbMenu(work::Record::Task(tasks::task_of(&id)))]
                    }
                    ListKey::Inspector => {
                        self.toggle_inspector();
                        Vec::new()
                    }
                })
            }
            (Destination::Documents, None) => {
                let project = self
                    .documents
                    .with_untracked(|state| state.project.clone())?;
                let action = self.feed.with_untracked(|feed| {
                    let tree = crate::model::documents::served_tree(feed, &project)?;
                    self.documents.with_untracked(|state| state.key(tree, key))
                })?;
                self.documents_act(action);
                Some(Vec::new())
            }
            (Destination::Home, None) => self.feed.with_untracked(|feed| {
                let (order, selected) = self.home.with_untracked(|state| {
                    let order = home::order(feed, &scope, state);
                    let selected = list::settled(&order, state.selected.as_ref());
                    (order, selected)
                });
                Some(match list::key(key, &order, selected.as_ref())? {
                    ListKey::Select(id) => {
                        self.home.update(|state| state.selected = Some(id));
                        Vec::new()
                    }
                    ListKey::Open(id) => vec![Effect::OpenLive(home::live_of(feed, &id))],
                    ListKey::More(id) => vec![Effect::VerbMenu(home::record_of(feed, &id))],
                    ListKey::Inspector => Vec::new(),
                })
            }),
            _ => None,
        }
    }
}

impl AppState {
    /// Untracked: whether Home is in view with Ask's composer docked at its foot: a terminal
    /// (the desktop has the side pane instead), no page over it, served, and not the assistant-only landing.
    fn home_docks_composer(&self) -> bool {
        self.form == crate::model::Form::Terminal
            && self
                .nav
                .with_untracked(|nav| nav.destination == Destination::Home && nav.pages.is_empty())
            && self.data.get_untracked() != DataState::Disconnected
            && untracked(|| self.workspace_mode()) != WorkspaceMode::AssistantOnly
    }

    /// Tracked: the confirm sheet, the refusal sheet, the Agents switcher, the rewind sheet, the
    /// New build sheet, the Remove sheet, a configuration proposal's review or the action composer
    /// is up.
    pub(super) fn sheet_open(&self) -> bool {
        self.confirm.with(Option::is_some)
            || self.gate_open.with(Option::is_some)
            || self.switcher.get()
            || self.refusal.with(Option::is_some)
            || self.agents.with(|state| {
                state.rewind.is_some() || state.start.open || state.removing.is_some()
            })
            || self.work.with(|state| state.composer.is_some())
            || self.documents.with(|state| state.draft.is_some())
            || self.proposals.with(|state| state.open.is_some())
    }
}
