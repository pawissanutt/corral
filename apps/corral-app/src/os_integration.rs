//! Native desktop entry points. The shortcut raises the real Ask composer, not the fixture
//! hotkey illustration. Closing the main window hides it so its root and shortcut stay alive;
//! a later launch or a Dock reopen shows it again; Quit in the tray ends the process. NSH
//! releases root-owned registrations on unmount.
//!
//! `CORRAL_ASK_SHORTCUT` overrides `mod+shift+space` (NSH keystroke syntax). Linux may ask the
//! owner to choose a binding through the desktop portal; no global keys are claimed on web/TUI.

mod tray;

use std::cell::RefCell;

use nsh_core::desktop::{Shortcut, WindowAttributes};
use nsh_core::element::desktop::{
    Window, WindowRef, current_window, on_reopen, register_global_shortcut,
};
use nsh_core::platform::Os;
use nsh_core::prelude::*;

use crate::state::AppState;

const DEFAULT_SHORTCUT: &str = "mod+shift+space";

/// The main window's size when it first opens, set by the desktop binary before it runs the app.
/// Unset (headless tests) the window fills the surface it opens on.
static LAUNCH_SIZE: std::sync::OnceLock<(f32, f32)> = std::sync::OnceLock::new();

/// Opens the main window at `width` by `height` points; the first call wins.
pub fn launch_size(width: f32, height: f32) {
    let _ = LAUNCH_SIZE.set((width, height));
}

thread_local! {
    /// The open main window's ref (NSH 0.7's `main_window()` is the invisible application host,
    /// which never shows, hides or takes focus), kept by [`remember_window`] from inside it.
    static MAIN: RefCell<Option<WindowRef>> = const { RefCell::new(None) };
}

/// The main window's desktop behaviour: its close button hides it, so the root, tray and
/// global shortcut stay alive until the tray's Quit.
pub(crate) fn main_window(window: Window) -> Window {
    let mut attributes = WindowAttributes::default();
    attributes.close_on_press = Some(false);
    let window = match LAUNCH_SIZE.get() {
        Some(&(width, height)) => window.default_size(size(px(width), px(height))),
        None => window,
    };
    window.attributes(attributes).on_close_press(|_| {
        if let Some(main) = MAIN.with_borrow(Clone::clone) {
            main.hide();
        }
    })
}

/// Called while the main window's content renders: keeps its ref for the tray and shortcut.
pub(crate) fn remember_window() {
    let main = current_window();
    MAIN.with_borrow_mut(|slot| *slot = Some(main));
}

/// Shows the main window if it was hidden and gives it the focus.
pub(crate) fn raise() {
    if let Some(main) = MAIN.with_borrow(Clone::clone) {
        main.show();
        main.focus();
    }
}

/// Installed once under the app root, never under the drawer's shorter-lived owner.
pub(crate) fn install(app: AppState) {
    if !os().is_desktop() {
        return;
    }
    tray::install(app);
    // A second launch (Windows, Linux) or a Dock/Finder reopen (macOS): NSH 0.7 only reports
    // it, and the app shows the window it wants.
    on_reopen(raise);

    let shortcut = match std::env::var("CORRAL_ASK_SHORTCUT") {
        Ok(shortcut) => shortcut,
        Err(std::env::VarError::NotPresent) => DEFAULT_SHORTCUT.to_owned(),
        Err(error) => {
            app.toast(format!("Ask global shortcut was not registered: {error}"));
            return;
        }
    };
    // NSH's registration panics on invalid syntax; an owner override must fail visibly instead.
    if let Err(error) = Shortcut::parse(&shortcut, os() == Os::MacOs) {
        app.toast(format!("Ask global shortcut was not registered: {error}"));
        return;
    }
    let registered = register_global_shortcut(&shortcut, move || {
        raise();
        app.open_ask();
    });
    spawn(async move {
        if !registered.await {
            app.toast(format!(
                "Ask global shortcut {shortcut} is unavailable or already in use. Use Ask in Corral or set CORRAL_ASK_SHORTCUT and restart."
            ));
        }
    });
}
