//! A project file opened over the page in view, and the steps its preview offers.

use nsh_core::platform::Os;
use nsh_core::prelude::*;

use super::AppState;
use crate::model::Route;
use crate::model::files::{self, FileTarget, Version};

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
}
