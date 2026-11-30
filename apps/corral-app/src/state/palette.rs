//! Named palettes on this device: the stored slots, and the app's tokens replaced while it runs
//! whenever a slot changes, so an open view redraws in the new colours without a restart or
//! a reconnect.

use nsh_core::prelude::*;
use nsh_core::storage::Storage;

use super::AppState;
use crate::model::Form;
use crate::model::palette::{self, Palettes};
use crate::model::theme_catalog::Appearance;

const LIGHT_KEY: &str = "corral.palette.light";
const DARK_KEY: &str = "corral.palette.dark";

/// The slots as this device stored them; none stored is the original theme.
pub(super) fn load() -> Palettes {
    Palettes {
        light: palette::parse_slot(Storage::get_item(LIGHT_KEY).as_deref()),
        dark: palette::parse_slot(Storage::get_item(DARK_KEY).as_deref()),
    }
}

/// Keeps the drawn tokens and the stored slots in step with `app.palettes`. The tokens the app
/// launched with are left alone until a named palette is drawn, so an owner who never picks
/// one is drawn exactly as before.
pub(super) fn install(app: AppState) {
    // NSH's terminal platform draws every app colour as one of the terminal's own 16 colour
    // meanings over the terminal's own ground, never as RGB, so a catalog's pairs cannot be
    // painted there. The catalog's rule for that case is the terminal's default ink and
    // ground, with glyphs, markers and signs for status, focus, selection and diff lines,
    // which the terminal form draws whatever the palette.
    let catalog_colors = app.form != Form::Terminal;
    // What the app launched with: the original theme as this build's root supplies it.
    let launched = untracked(tokens);
    let replaced = stored(false);
    effect(move || {
        let palettes = app.palettes.get();
        // Storage refusal only loses the choice for the next launch.
        let _ = Storage::set_item(LIGHT_KEY, palette::slot_slug(palettes.light.as_deref()));
        let _ = Storage::set_item(DARK_KEY, palette::slot_slug(palettes.dark.as_deref()));
        match palette::theme(&palettes, catalog_colors) {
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
        self.palettes
            .update(|palettes| palettes.set(appearance, id.map(str::to_owned)));
    }
}
