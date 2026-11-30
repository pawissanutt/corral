//! A project file opened over the page in view, and the steps its preview offers.

use nsh_core::platform::Os;
use nsh_core::prelude::*;

use super::AppState;
use crate::model::Destination;
use crate::model::Route;
use crate::model::files::{self, FileTarget, Version, browse};

/// Insight › Files' own state, the tree shown in an open file's place and Open file's way back.
#[derive(Clone, Copy)]
pub struct FilesUi {
    /// The Files page: the project and exact version browsed, the folder, search and selection.
    pub page: Signal<browse::State>,
    /// The open file's folder shown in the preview's place (Show in folder over another page),
    /// for that file only, with its own tree state.
    pub folder: Signal<Option<(FileTarget, browse::State)>>,
    /// The page Open file left for Files, with its name, for Files' way back to it.
    pub from: Signal<Option<(String, crate::model::NavState)>>,
    /// Counts explicit scope switches, which Files follows; a saved scope that only settles
    /// once the projects arrive is not one, so it never moves a deep link.
    pub switched: Signal<u32>,
    /// The switches Files has followed.
    pub followed: Signal<u32>,
    /// The phone's Open file waits to push Files until the palette's sheet has gone.
    pub over_after_palette: Signal<bool>,
}

impl FilesUi {
    /// Files at the place a launch address names, else at rest.
    pub(super) fn new(launch: Option<&crate::model::address::Place>) -> FilesUi {
        let page = match launch {
            Some(crate::model::address::Place::Files(at)) => browse::State::at(at.clone()),
            _ => browse::State::default(),
        };
        FilesUi {
            page: signal(page),
            folder: signal(None),
            from: signal(None),
            switched: signal(0),
            followed: signal(0),
            over_after_palette: signal(false),
        }
    }

    /// A place named outright (Open file, an address, Show in folder) is where Files stands:
    /// scope switches made before it are not followed over it.
    pub fn settle_switches(&self) {
        self.followed.set(self.switched.get_untracked());
    }

    pub(super) fn reset(&self) {
        self.page.set(browse::State::default());
        self.folder.set(None);
        self.from.set(None);
        self.over_after_palette.set(false);
    }
}

impl AppState {
    /// Opens `target` over the page in view; the page stays as it is under it. Ask over the
    /// page elsewhere than the desktop closes, so the file shows.
    pub fn open_file(&self, target: FileTarget) {
        if !crate::model::dock::supported(self.form) && self.is_open(crate::model::Overlay::Ask) {
            self.close(crate::model::Overlay::Ask);
        } else if let Some(overlay) = self.overlay_over_page() {
            // Ask laid over a narrow page would hide the file it opened.
            self.close(overlay);
        }
        self.files.folder.set(None);
        self.change(|nav| nav.open_file(target));
    }

    /// The web page's origin, which a file link must name to open in place.
    pub fn page_origin(&self) -> Option<String> {
        super::address::page_origin()
    }

    /// Closes the file open over the page in view; whether one was.
    pub fn close_file(&self) -> bool {
        if self.nav.with_untracked(|nav| nav.file().is_none()) {
            return false;
        }
        self.files.folder.set(None);
        if !super::address::dismiss_file() {
            self.back();
        }
        true
    }

    /// Pins the open file to the exact version its selection resolved to, while that file is
    /// still the one open: its address and copied link name that version from then on.
    pub fn pin_file(&self, opened: &FileTarget, version: Version) {
        if self.nav.with_untracked(|nav| nav.file() != Some(opened)) {
            return;
        }
        let pinned = Route::File(opened.at(version));
        self.nav.update(|nav| {
            if let Some(top) = nav.pages.last_mut() {
                *top = pinned;
            }
        });
    }

    /// Copies the open file's link: on the web the page's own origin with the file's address,
    /// elsewhere the address alone, which any Corral page opens.
    pub fn copy_file_link(&self, path: &str) {
        let app = *self;
        let path = path.to_owned();
        let copy = move |link: String| {
            crate::ui::composer::copier(app)(&link);
            app.toast("Link copied");
        };
        if try_os() != Some(Os::Web) {
            copy(path);
            return;
        }
        spawn(async move {
            let origin = match super::address::page_origin() {
                Some(origin) => Some(origin),
                None => app_url().await.as_deref().and_then(files::origin),
            };
            let link = origin.map_or_else(|| path.clone(), |origin| format!("{origin}{path}"));
            copy(link);
        });
    }

    /// Runs a Files action on the page's state.
    pub fn files_act(&self, action: browse::Action) {
        self.files.page.update(|state| state.act(action));
    }

    /// Show in folder: the open file's folder at exactly the preview's version, the file
    /// selected. Over Files itself the page moves there and the preview closes; over any other
    /// page the folder takes the preview's place, so that page stays under it as it was and
    /// leaving the folder returns to it.
    pub fn show_in_folder(&self, target: &FileTarget) {
        if target.version.source().is_none() {
            return;
        }
        let at = browse::At::of_file(target);
        self.files.settle_switches();
        let over_files = self
            .nav
            .with_untracked(|nav| nav.destination == Destination::Files && nav.live().is_none());
        if over_files {
            // Closed in place: the browser's Back would arrive at Files' earlier address after
            // the move and take the page back there.
            self.files.folder.set(None);
            self.files_act(browse::Action::At(at));
            super::address::take_file_entry();
            self.back();
        } else {
            self.files
                .folder
                .set(Some((target.clone(), browse::State::at(at))));
        }
    }

    /// From the folder shown in the preview's place, back to the file's preview.
    pub fn show_file_again(&self) {
        self.files.folder.set(None);
    }

    /// Open file: Files at the project and version of the page in view (the open file's, a
    /// task's HEAD, a run's own worktree), else the scoped project's HEAD, else asking for a
    /// project; the search takes the keyboard. Files offers a way back to the page left.
    pub fn open_file_finder(&self) {
        let scope = untracked(|| match self.project_scope() {
            crate::model::projects::Scope::Project(id) => Some(id.to_string()),
            crate::model::projects::Scope::All => None,
        });
        let nav = self.nav.get_untracked();
        let caller = self
            .feed
            .with_untracked(|feed| browse::caller(feed, &nav, scope.as_deref()));
        let on_files = nav.destination == Destination::Files && nav.live().is_none();
        if !on_files {
            self.files.from.set(Some((caller_name(&nav), nav.clone())));
        }
        let file = nav.file().cloned();
        self.files.page.update(|state| match (caller, file) {
            (Some(_), Some(file)) => state.act(browse::Action::At(browse::At::of_file(&file))),
            // From Files itself, its own project and version are the caller's.
            _ if on_files && state.project.is_some() => {}
            (Some((project, version)), None) => {
                // A HEAD caller resolves HEAD afresh rather than reusing an older pin.
                let same =
                    state.project.as_deref() == Some(project.as_str()) && state.version == version;
                if !same {
                    state.act(browse::Action::At(browse::At {
                        project,
                        version,
                        folder: String::new(),
                        selected: None,
                    }));
                }
            }
            (None, _) => *state = browse::State::default(),
        });
        self.files.settle_switches();
        // The phone pushes Files over the page in view, which Back then shows as it was.
        if self.form == crate::model::Form::Phone {
            // Once the palette's sheet has gone with its history entry: pushed while it still
            // closes, its entry's removal would step back off Files' and leave the address on
            // the page under (`ui::palette`).
            self.files.over_after_palette.set(true);
            return;
        } else {
            self.go(Destination::Files);
        }
        self.run(vec![crate::model::effect::Effect::Focus(
            browse::SEARCH_FIELD,
        )]);
    }

    /// Files where `at` stands, `open` in its preview, with Files' way back to the page in
    /// view (a session's Files at its own worktree). The phone pushes Files over that page, so
    /// Back returns to it as it was.
    pub fn browse_files(&self, at: browse::At, open: Option<FileTarget>) {
        let nav = self.nav.get_untracked();
        if !(nav.destination == Destination::Files && nav.live().is_none()) {
            self.files.from.set(Some((caller_name(&nav), nav.clone())));
        }
        self.files_act(browse::Action::At(at));
        self.files.settle_switches();
        if self.form == crate::model::Form::Phone {
            self.change(|nav| nav.open_files_over());
        } else {
            self.go(Destination::Files);
        }
        if let Some(target) = open {
            self.open_file(target);
        }
    }

    /// The session's own Files view at `path`, for what the shared preview does not draw.
    pub fn open_session_files(&self, session: crate::model::Id, path: String) {
        use crate::model::session::{Action, FilesAction};
        self.files.from.set(None);
        self.open_live(crate::model::Live::Session(session.clone()));
        self.session_input(
            Action::Files(FilesAction::Classic {
                session,
                path: Some(path),
            }),
            false,
        );
    }

    /// The palette's sheet has gone: Files that the phone's Open file waited with goes over the
    /// page in view now.
    pub fn palette_gone(&self) {
        if !self.files.over_after_palette.get_untracked() {
            return;
        }
        self.files.over_after_palette.set(false);
        self.change(|nav| nav.open_files_over());
        self.run(vec![crate::model::effect::Effect::Focus(
            browse::SEARCH_FIELD,
        )]);
    }

    /// Back to the page Open file left for Files, as it was opened.
    pub fn return_from_files(&self) {
        let Some((_, was)) = self.files.from.get_untracked() else {
            return;
        };
        self.files.from.set(None);
        if self
            .nav
            .with_untracked(|nav| matches!(nav.pages.last(), Some(Route::Files { .. })))
        {
            self.back();
            return;
        }
        self.go(was.destination);
        let task_tab = was.task_tab;
        for route in was.pages {
            match route {
                Route::Live(live) => self.change(|nav| {
                    nav.open_live(live);
                    nav.task_tab = task_tab;
                }),
                Route::File(target) => self.open_file(target),
                Route::Files { .. } => {}
            }
        }
    }
}

/// What a page is called on Files' way back to it.
fn caller_name(nav: &crate::model::NavState) -> String {
    match nav.live() {
        Some(live) => live.id().to_string(),
        None => nav.destination.label().to_owned(),
    }
}
