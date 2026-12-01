//! Corral's app shell: the navigation frame on desktop and web, phone and terminal. `nsh run`,
//! `nsh package` and `cargo run` mount [`App`].

pub mod client;
pub mod model;
#[cfg(all(
    not(target_arch = "wasm32"),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
mod os_integration;
#[cfg(all(
    not(target_arch = "wasm32"),
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
pub use os_integration::launch_size;
pub mod screens;
pub mod shell;
pub mod state;
pub mod ui;

use nsh_core::element::Idiom;
use nsh_core::prelude::*;

use crate::model::Form;
use crate::state::AppState;
use crate::ui::tokens::{Token, color, redrawn};

/// The app's UI set (`nsh.json` `"rust"`): its root component and the files of `assets/`, whose
/// fonts the engine registers before the first render.
#[native_module("corral/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
    registry.assets(assets!());
}

/// A tablet whose longer edge reaches this gets the desktop shell, whose sidebar folds to its
/// rail while the window is narrow; a smaller one keeps the phone's tabs. The longer edge, so
/// turning the tablet does not change the shell it started with.
const PAD_DESKTOP: f32 = 900.0;

/// The root: the shell of the device's idiom over the app's state.
#[component]
pub fn App() -> impl IntoElement {
    let form = match idiom() {
        Idiom::Terminal => Form::Terminal,
        Idiom::Desktop => Form::Desktop,
        Idiom::Pad if long_edge() >= PAD_DESKTOP => Form::Desktop,
        _ => Form::Phone,
    };
    let app = AppState::install(form);
    crate::ui::composer::install_terminal_copy(app);
    // NSH 0.7's desktop root is an invisible application host: the app's UI shows only in a
    // window it declares (a headless test on a desktop OS opens it too). Off the desktop OSes
    // and in a terminal the window's content is the app's one surface, so every form shares
    // this tree.
    let main = nsh_core::element::desktop::window()
        .id("main")
        .title("Corral");
    #[cfg(all(
        not(target_arch = "wasm32"),
        any(target_os = "linux", target_os = "macos", target_os = "windows")
    ))]
    let main = if form == Form::Desktop {
        os_integration::install(app);
        os_integration::main_window(main)
    } else {
        main
    };
    main.content(move || {
        #[cfg(all(
            not(target_arch = "wasm32"),
            any(target_os = "linux", target_os = "macos", target_os = "windows")
        ))]
        if form == Form::Desktop {
            os_integration::remember_window();
        }
        frame(app, form)
    })
    .into_element()
}

/// The shell of `form` over the app's state, inside the main window.
fn frame(app: AppState, form: Form) -> impl IntoElement {
    // The app's Markdown type for every text view, from the root: the core makes a text view
    // where it mounts it, and the shell's first mount does not see the type a view under it
    // provides, so a reply shown before any redraw (a reload) lost Colorful Markdown and the
    // app's type. Views that provide their own still refine it once they are built again.
    crate::screens::markdown::provide_styles(app);
    // The phone keeps its stack of pages across a palette's redraw itself.
    let frame = match form {
        Form::Desktop => redrawn(move || shell::desktop::shell(app)),
        Form::Phone => shell::phone::shell(app),
        Form::Terminal => redrawn(move || shell::terminal::shell(app)),
    };
    view()
        .flex_1()
        .element_ref(&app.focus_root)
        .bg(move || color(Token::Bg))
        .text_color(move || color(Token::Ink))
        .child(frame)
}

/// The window's longer edge, read once: the shell is chosen when the app starts.
fn long_edge() -> f32 {
    let size = untracked(window);
    size.width.0.max(size.height.0)
}
