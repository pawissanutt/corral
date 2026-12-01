//! Named palettes on this device: the stored slots, and the app's tokens replaced while it runs
//! whenever a slot or Quiet/Colorful Markdown changes, so an open view redraws in the new
//! colours without a restart or a reconnect.

use nsh_core::prelude::*;
use nsh_core::storage::Storage;

use super::AppState;
use crate::model::Form;
use crate::model::palette::{self, Palettes, ShellTone};
use crate::model::theme_catalog::Appearance;

const LIGHT_KEY: &str = "corral.palette.light";
const DARK_KEY: &str = "corral.palette.dark";
const LIGHT_SHELL_KEY: &str = "corral.shell.light";

/// The slots as this device stored them; none stored is the original theme.
pub(super) fn load() -> Palettes {
    Palettes {
        light: palette::parse_slot(Storage::get_item(LIGHT_KEY).as_deref()),
        dark: palette::parse_slot(Storage::get_item(DARK_KEY).as_deref()),
        light_shell: ShellTone::parse(Storage::get_item(LIGHT_SHELL_KEY).as_deref()),
    }
}

/// Keeps the drawn tokens and the stored slots in step with `app.palettes`. The tokens the app
/// launched with are left alone until a named palette is drawn, so an owner who never picks
/// one is drawn exactly as before.
pub(super) fn install(app: AppState) {
    // NSH's terminal platform draws every app colour as one of the terminal's own 16 colour
    // meanings over the terminal's own ground, never as RGB, at any colour depth, so a
    // catalog's pairs cannot be painted there. A named palette there takes the catalog's rule
    // for that case: the terminal's default ink and ground.
    let look = if app.form == Form::Terminal {
        palette::Look::TerminalDefault
    } else {
        palette::Look::Catalog
    };
    // What the app launched with: the original theme as this build's root supplies it.
    let launched = untracked(tokens);
    let replaced = stored(false);
    // Only Quiet or Colorful reaches the tokens; a phrase or cue change does not redraw them.
    let markdown = computed(move || app.reading.with(|choice| choice.markdown));
    // Stored apart from the tokens, so Apply stores without drawing the tokens again.
    effect(move || {
        if app.appearance.editing() {
            return;
        }
        app.palettes.with(|palettes| {
            // Storage refusal only loses the choice for the next launch.
            let _ = Storage::set_item(LIGHT_KEY, palette::slot_slug(palettes.light.as_deref()));
            let _ = Storage::set_item(DARK_KEY, palette::slot_slug(palettes.dark.as_deref()));
            let _ = Storage::set_item(LIGHT_SHELL_KEY, palettes.light_shell.slug());
        });
    });
    effect(move || {
        let palettes = app.palettes.get();
        let markdown = markdown.get();
        match palette::theme(&palettes, look, markdown) {
            // The embedded theme and catalog are read in tests, so an unreadable result
            // keeps the tokens drawn rather than blanking the app.
            Some(json) => {
                if let Ok(tokens) = nsh_base::tokens_of(Some(&json)) {
                    set_tokens(tokens);
                    replaced.replace(true);
                }
            }
            None if replaced.replace(false) => set_tokens((*launched).clone()),
            None => {}
        }
    });
}

impl AppState {
    /// Chooses the preset an appearance slot draws (`None`: the original theme).
    pub fn set_palette(&self, appearance: Appearance, id: Option<&str>) {
        // Choosing the slot's current preset again changes nothing, so nothing hears of it.
        if self
            .palettes
            .with_untracked(|palettes| palettes.slot(appearance) == id)
        {
            return;
        }
        self.palettes
            .update(|palettes| palettes.set(appearance, id.map(str::to_owned)));
    }
}
