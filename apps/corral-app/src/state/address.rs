//! The browser's address bar. The page's path names the place the navigation shows, so a
//! reload or a link opens there, and each destination or page the owner visits on the desktop
//! is an entry the browser's Back and Forward return to. The phone's stack already makes its
//! pages the browser's entries, so there the address only follows (its shell tells which
//! Settings section is open). Native and terminal forms
//! have no address; they restore the stored destination.

use nsh_core::platform::Os;
use nsh_core::prelude::*;
use nsh_core::url_scheme::HistoryBehavior;

use super::AppState;
use crate::model::address::{Place, Shown, field_page, url_address, url_place};
use crate::model::files;
use crate::model::{Destination, Form, Live, TaskTab};

/// The place the page was opened at, read before the first screen is built so a reload never
/// shows another one first.
pub(super) fn launched() -> Option<Place> {
    #[cfg(target_arch = "wasm32")]
    {
        let url = web_sys::window()?.location().href().ok()?;
        url_place(&url)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        None
    }
}

thread_local! {
    /// Files' files that took the tree's entry, each with that tree's place: Forward onto one
    /// opens it over the tree again, not over whatever shows then.
    static ON_FILES: std::cell::RefCell<Vec<(Place, Place)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The address's entry for the open file was pushed over the entry of the page under it,
    /// so the browser's own Back is how the file closes.
    static FILE_OVER_SOURCE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The page entry and the file entry the app pushed over it, the last time it did: only
    /// Forward from that page onto that file has the app's own entry under it again.
    static PUSHED: std::cell::RefCell<Option<(Place, Place)>> = const { std::cell::RefCell::new(None) };
    /// The open file is being dismissed (Close, Escape): the page under it is not a new step.
    static DISMISSING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The web page's origin (`https://host`), once known.
    static ORIGIN: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// The web page's origin (`https://host:port`); none elsewhere or before it is known.
pub(crate) fn page_origin() -> Option<String> {
    // In the browser the page's location says it at once, before anything is drawn.
    #[cfg(target_arch = "wasm32")]
    if let Some(origin) = web_sys::window()
        .and_then(|window| window.location().origin().ok())
        .as_deref()
        .and_then(files::origin)
    {
        return Some(origin);
    }
    ORIGIN.with(|origin| origin.borrow().clone())
}

/// Closes the open file by the browser's own Back when its entry was pushed over the page
/// under it, so Forward opens it again and no entry repeats the page; whether it did. Otherwise
/// the caller goes back itself, and the page under the file takes the file's entry.
pub(super) fn dismiss_file() -> bool {
    DISMISSING.with(|dismissing| dismissing.set(true));
    if !FILE_OVER_SOURCE.with(std::cell::Cell::get) {
        return false;
    }
    #[cfg(target_arch = "wasm32")]
    {
        let history = web_sys::window().and_then(|window| window.history().ok());
        if history.is_some_and(|history| history.back().is_ok()) {
            DISMISSING.with(|dismissing| dismissing.set(false));
            FILE_OVER_SOURCE.with(|over| over.set(false));
            return true;
        }
    }
    false
}

/// The open file is leaving without the browser's Back: the page under it takes the file's
/// entry rather than adding one.
pub(super) fn take_file_entry() {
    DISMISSING.with(|dismissing| dismissing.set(true));
    FILE_OVER_SOURCE.with(|over| over.set(false));
}

/// How many of Files' files [`ON_FILES`] remembers.
const ON_FILES_KEPT: usize = 16;

fn href(place: &Place) -> String {
    format!("/{}", place.path())
}

impl AppState {
    /// Keeps the address on the place shown, and shows the place of every address the browser
    /// moves to itself: Back, Forward, or an entry an earlier load of the page left behind.
    pub(super) fn follow_address(self) {
        if try_os() != Some(Os::Web) {
            return;
        }
        let form = self.form;
        spawn(async move {
            let origin = app_url().await.as_deref().and_then(files::origin);
            ORIGIN.with(|known| *known.borrow_mut() = origin);
        });
        // A field's link opened the page: the field takes the focus once it shows.
        if let Some(key) = self.settings_search.linked.get_untracked() {
            self.open_field(key);
        }
        let linked = self.settings_search.linked;
        let place = computed(move || self.nav.with(|nav| self.place_of(nav)));
        // The place the address already names: what the page was opened at, the last one
        // written, or the one the browser moved to.
        let named = stored(None::<Place>);
        effect(move || {
            let now = place.get();
            // Another page forgets the field: coming back names the page alone. The phone's
            // Settings list, shown before its section is pushed, is not another page.
            if !matches!(
                now,
                Place::Field(_) | Place::Destination(Destination::Settings)
            ) && linked.with_untracked(Option::is_some)
            {
                linked.set(None);
            }
            let was = named.replace(Some(now.clone()));
            let dismissed = DISMISSING.with(|dismissing| dismissing.replace(false));
            let history = match &was {
                Some(was) if *was == now => return,
                // Closing a file shows the page it was over: that page takes the file's entry.
                Some(Place::File(_)) if dismissed => HistoryBehavior::Replace,
                // A file opened from Files is a step within it: Back leaves Files for its caller.
                Some(tree @ (Place::Files(_) | Place::Destination(Destination::Files)))
                    if matches!(now, Place::File(_)) =>
                {
                    ON_FILES.with(|files| {
                        let mut files = files.borrow_mut();
                        files.retain(|(file, _)| *file != now);
                        files.push((now.clone(), tree.clone()));
                        let extra = files.len().saturating_sub(ON_FILES_KEPT);
                        files.drain(..extra);
                    });
                    HistoryBehavior::Replace
                }
                Some(was) if form == Form::Desktop && !was.same_page(&now) => HistoryBehavior::Push,
                _ => HistoryBehavior::Replace,
            };
            let over = match (&was, &now) {
                // Another version of the same file takes its entry, still over the same page.
                (Some(Place::File(_)), Place::File(_)) => {
                    let over = FILE_OVER_SOURCE.with(std::cell::Cell::get);
                    if over {
                        PUSHED.with(|pushed| {
                            if let Some((_, file)) = pushed.borrow_mut().as_mut() {
                                *file = now.clone();
                            }
                        });
                    }
                    over
                }
                (Some(source), Place::File(_)) if matches!(history, HistoryBehavior::Push) => {
                    let pair = (source.clone(), now.clone());
                    PUSHED.with(|pushed| *pushed.borrow_mut() = Some(pair));
                    true
                }
                _ => false,
            };
            FILE_OVER_SOURCE.with(|cell| cell.set(over));
            // A refused address only loses the place for the next reload.
            let _ = set_app_url_with(href(&now), history);
        });
        let follow = move |url: String| {
            let Some(target) = url_place(&url) else {
                return;
            };
            // A former address names its new home: the entry takes the home's own path.
            let target = match target {
                Place::Project(id) => {
                    self.open_project(id);
                    place.get_untracked()
                }
                target => target,
            };
            // A former path (`/activity/system/runtime`) names a place whose own path differs:
            // the entry takes the place's own path, without a new entry.
            if url_address(&url) != href(&target) {
                let _ = set_app_url(href(&target));
            }
            // The entry has this address already: arriving there must not write another. Forward
            // from a page onto its file's entry has that page's entry under it again.
            let was = named.replace(Some(target.clone()));
            // Not any arrival from a page: Back onto a file entry from a later page, or onto one
            // the app did not push, has an entry under it the app cannot vouch for.
            let over = form == Form::Desktop
                && matches!(target, Place::File(_))
                && was.is_some_and(|was| {
                    PUSHED.with(|pushed| {
                        pushed
                            .borrow()
                            .as_ref()
                            .is_some_and(|(source, file)| *source == was && *file == target)
                    })
                });
            FILE_OVER_SOURCE.with(|cell| cell.set(over));
            if place.get_untracked() == target {
                return;
            }
            // Back from a file the app opened returns to the page under it as it was: only the
            // file goes.
            let under = untracked(|| {
                let mut nav = self.nav.get();
                (nav.file().is_some() && nav.back()).then(|| self.place_of(&nav))
            });
            if under.as_ref() == Some(&target) {
                self.back();
            } else {
                // A file that took Files' entry opens over that tree again.
                let tree = ON_FILES.with(|files| {
                    files
                        .borrow()
                        .iter()
                        .find(|(file, _)| *file == target)
                        .map(|(_, tree)| tree.clone())
                });
                if let Some(tree) = tree.filter(|tree| place.get_untracked() != *tree) {
                    self.open_place(tree);
                }
                self.open_place(target.clone());
            }
            // A move the app did not make (unsaved Configuration edits ask first, a workspace
            // without that destination): the entry takes the address of what still shows.
            let shown = place.get_untracked();
            if shown != target {
                let _ = set_app_url(href(&shown));
                named.replace(Some(shown));
            }
        };
        spawn(async move {
            loop {
                follow(next_app_url_change().await.url);
            }
        });
        spawn(async move {
            loop {
                follow(next_url_scheme_open().await);
            }
        });
    }

    /// Tracked: the address of the page shown (`settings/advanced/limits`), without a field.
    pub fn page_address(self) -> String {
        match self.nav.with(|nav| self.place_of(nav)) {
            Place::Field(key) => field_page(&key).0.path(),
            place => place.path(),
        }
    }

    /// Tracked: the place `nav` shows, with what the shell shows over it.
    fn place_of(self, nav: &crate::model::NavState) -> Place {
        let shown = Shown {
            phone_section: self.phone_section.get(),
            phone_list: self.phone_list.get(),
        };
        let place = Place::of(nav, self.form, shown);
        if matches!(place, Place::Settings(..))
            && let Some(field) = self.linked_field(&place)
        {
            return field;
        }
        let place = self.documents.with(|state| place.with_document(state));
        let place = self.files.page.with(|state| place.with_files(state));
        if matches!(place, Place::Task(_, TaskTab::Changes)) {
            self.impact.with(|state| place.with_impact(state))
        } else {
            place
        }
    }

    /// Files an address names: on the phone over what shows (Forward onto Files that Open file
    /// pushed over a page keeps that page under it), elsewhere as the destination.
    fn show_files(&self) {
        let shown = self
            .nav
            .with_untracked(|nav| nav.destination == Destination::Files);
        if self.form == Form::Phone && !shown {
            self.change(|nav| nav.open_files_over());
        } else {
            self.go(Destination::Files);
        }
    }

    /// Shows the place an address names, as opening it by name does.
    fn open_place(&self, place: Place) {
        match place {
            // The library's own address names no document: Back from one shows the library.
            Place::Destination(Destination::Documents) => {
                if self.documents.with_untracked(|state| {
                    matches!(state.at, Some(crate::model::documents::Item::Document(_)))
                }) {
                    self.documents_act(crate::model::documents::Action::Open(None));
                }
                self.go(Destination::Documents);
            }
            Place::Destination(Destination::Files) => self.show_files(),
            Place::Destination(destination) => self.go(destination),
            Place::List(area) if self.form == Form::Phone => self.phone_list_open.set(Some(area)),
            Place::List(area) => self.go_area(area),
            Place::Project(id) => self.open_project(id),
            Place::Field(key) => self.open_field(key),
            Place::Document(project, id, revision) => self.open_document(project, id, revision),
            Place::Files(at) => {
                self.files.settle_switches();
                self.files_act(crate::model::files::browse::Action::At(at));
                self.show_files();
            }
            Place::TaskImpact(ref id, _) | Place::Task(ref id, TaskTab::Changes) => {
                // The address must not see a Changes tab with its previous view or pick.
                batch(|| {
                    self.change(|nav| place.clone().open(nav));
                    if self.nav.with_untracked(|nav| {
                        nav.task_tab == TaskTab::Changes
                            && matches!(nav.live(), Some(Live::Task(open)) if open == id)
                    }) {
                        self.impact.update(|state| place.restore_impact(state));
                    }
                });
            }
            place => self.change(|nav| place.open(nav)),
        }
    }
}
