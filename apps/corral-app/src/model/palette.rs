//! Named palettes over the app's own theme: which catalog preset fills the light and the dark
//! appearance slot, and the theme file that results. Pure; `state` applies it with NSH.
//!
//! The appearance (System, Light, Dark) stays the separate `ThemeChoice`: System follows the
//! device and draws the slot of its appearance, Light and Dark draw their slot whatever the
//! device shows. An empty slot is the app's original `theme.json`, so an owner who never picks
//! a palette keeps exactly the look they had.

use serde_json::{Map, Value};

use crate::model::theme_catalog::{self, Appearance, Preset};

/// The app's original theme, which every palette is laid over.
pub const BASE_THEME: &str = include_str!("../../theme.json");

/// Each app token and the catalog role that colours it under a named palette. Tokens are the
/// app's `theme.json` keys (shadcn's names for those NSH components read); roles are the
/// shared catalog's, so the pairs the catalog checks for contrast are the pairs drawn.
const ROLES: &[(&str, &str)] = &[
    ("background", "background"),
    ("foreground", "text"),
    ("card", "surface"),
    ("card-foreground", "text"),
    ("popover", "surface_dialog"),
    ("popover-foreground", "text"),
    ("primary", "accent"),
    ("primary-foreground", "on_accent"),
    ("secondary", "surface_raised"),
    ("secondary-foreground", "text"),
    ("muted", "surface_sunken"),
    ("muted-foreground", "secondary_text"),
    ("accent", "hover_background"),
    ("accent-foreground", "text"),
    ("destructive", "error"),
    ("border", "border"),
    ("input", "border_strong"),
    ("ring", "focus"),
    ("sidebar", "shell_background"),
    ("sidebar-foreground", "shell_text"),
    ("sidebar-accent", "shell_selection"),
    ("sidebar-accent-foreground", "shell_text"),
    ("sidebar-border", "shell_border"),
    ("selection", "selection_background"),
    ("bg-sunk", "surface_sunken"),
    ("surface", "surface"),
    ("surface-2", "surface_key"),
    ("shell", "shell_background"),
    ("shell-ink", "shell_text"),
    ("shell-ink-2", "shell_secondary"),
    ("shell-sel", "shell_selection"),
    ("shell-rule", "shell_border"),
    ("rule", "border"),
    ("rule-2", "border_strong"),
    ("ink-2", "text"),
    ("ink-3", "secondary_text"),
    ("ink-4", "secondary_text"),
    ("sel", "selection_background"),
    ("hover", "hover_background"),
    ("focus", "focus"),
    // Statuses: each ink on its own paired fill, as the catalog checks them. A status is
    // also always said by a word or glyph, so two sharing a hue stay told apart.
    ("you", "warning"),
    ("you-bg", "warning_background"),
    ("corral", "accent"),
    ("corral-bg", "selection_background"),
    ("worker", "info"),
    ("worker-bg", "info_background"),
    ("held", "warning"),
    ("held-bg", "warning_background"),
    ("fail", "error"),
    ("fail-bg", "error_background"),
    ("ok", "success"),
    ("ok-bg", "success_background"),
    ("diff-add", "diff_added_background"),
    ("diff-add-ink", "diff_added_text"),
    ("diff-add-text", "diff_added_text"),
    ("diff-del", "diff_removed_background"),
    ("diff-del-ink", "diff_removed_text"),
    ("diff-del-text", "diff_removed_text"),
    // The shell keeps to its own roles: the catalog checks only shell text on the shell, and a
    // light preset's status inks do not read on its dark shell. The dot, the frame, the word
    // and the pill still tell the tones apart.
    ("shell-focus", "shell_focus"),
    ("shell-ok", "shell_text"),
    ("shell-held", "shell_text"),
    ("shell-you", "shell_text"),
    ("shell-fail", "error_background"),
    ("shell-on-fail", "text"),
    // The ring of a control on the shell; the original theme keeps its body focus there.
    ("shell-control-focus", "shell_focus"),
    // A diff's changed word: the original theme tints it with its row's ink, which a palette
    // checks only on the row's fill, so a palette leaves it untinted and underlined instead
    // (the underline is transparent in the original theme).
    ("diff-add-word", CLEAR),
    ("diff-del-word", CLEAR),
    ("diff-add-mark", "diff_added_text"),
    ("diff-del-mark", "diff_removed_text"),
    // An artifact's or a document's diff preview: the line's fill under its ink, clear in the
    // original theme, which draws those lines in their status ink alone.
    ("diff-line-add", "diff_added_background"),
    ("diff-line-del", "diff_removed_background"),
];

/// A literal, fully transparent colour in place of a role.
const CLEAR: &str = "#00000000";

/// The fills of `theme.json`: grounds, surfaces, bands and status washes. Under a terminal's
/// default colours each is the terminal's own ground, so nothing is filled.
const FILLS: &[&str] = &[
    "background",
    "card",
    "popover",
    "primary",
    "secondary",
    "muted",
    "accent",
    "sidebar",
    "sidebar-accent",
    "selection",
    "bg-sunk",
    "surface",
    "surface-2",
    "shell",
    "shell-sel",
    "sel",
    "hover",
    "you-bg",
    "corral-bg",
    "worker-bg",
    "held-bg",
    "fail-bg",
    "ok-bg",
    "diff-add",
    "diff-del",
    "shell-fail",
    "diff-add-word",
    "diff-del-word",
    "diff-line-add",
    "diff-line-del",
];

/// The quiet inks and rules: a fade of the terminal's own foreground under its default colours.
const QUIET: &[&str] = &[
    "muted-foreground",
    "border",
    "input",
    "sidebar-border",
    "shell-ink-2",
    "shell-rule",
    "rule",
    "rule-2",
    "ink-3",
    "ink-4",
];

/// How a named palette is drawn on this form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// The catalog's colours, painted as they are (desktop, web, phone).
    Catalog,
    /// The terminal's own default ink and ground, the catalog's rule wherever its pairs cannot
    /// be painted (NSH 0.7.2 draws a terminal's colours as its 16 colour meanings, never RGB):
    /// every ink the foreground or a fade of it, every fill the terminal's ground, so status,
    /// focus, selection and diff lines are told by their glyphs, markers and signs.
    TerminalDefault,
}

/// The preset chosen for each appearance slot, as stored: `None` is the original theme. A
/// stored ID is kept as written, even one this build does not know, so a newer build's choice
/// survives a downgrade; drawing falls back without rewriting it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Palettes {
    pub light: Option<String>,
    pub dark: Option<String>,
}

/// What the stored word names: `original` (or nothing) is the app's own theme.
pub const ORIGINAL: &str = "original";

/// A stored slot's preset ID, `None` for the original theme.
pub fn parse_slot(stored: Option<&str>) -> Option<String> {
    stored
        .map(str::trim)
        .filter(|id| !id.is_empty() && *id != ORIGINAL)
        .map(str::to_owned)
}

/// The word stored for a slot.
pub fn slot_slug(id: Option<&str>) -> &str {
    id.unwrap_or(ORIGINAL)
}

impl Palettes {
    pub fn slot(&self, appearance: Appearance) -> Option<&str> {
        match appearance {
            Appearance::Light => self.light.as_deref(),
            Appearance::Dark => self.dark.as_deref(),
        }
    }

    pub fn set(&mut self, appearance: Appearance, id: Option<String>) {
        match appearance {
            Appearance::Light => self.light = id,
            Appearance::Dark => self.dark = id,
        }
    }

    /// Whether every slot is the original theme.
    pub fn original(&self) -> bool {
        self.light.is_none() && self.dark.is_none()
    }
}

/// The preset a slot draws: none for the original theme, a known one of the slot's appearance,
/// else the catalog's default for it (an unknown or wrong-appearance ID).
pub fn drawn(id: Option<&str>, appearance: Appearance) -> Option<(&'static str, &'static Preset)> {
    let catalog = theme_catalog::catalog().ok()?;
    id.and_then(|id| catalog.resolve_slot(Some(id), appearance))
}

/// The choices a slot offers: the original theme first, then the catalog's presets of that
/// appearance, Corral's first, each by its stable ID and label.
pub fn choices(appearance: Appearance) -> Vec<(Option<&'static str>, &'static str)> {
    let mut presets: Vec<(&'static str, &'static Preset)> = theme_catalog::catalog()
        .map(|catalog| {
            catalog
                .presets
                .iter()
                .filter(|(_, preset)| preset.appearance == appearance)
                .map(|(id, preset)| (id.as_str(), preset))
                .collect()
        })
        .unwrap_or_default();
    presets.sort_by_key(|(id, preset)| (preset.family != "corral", *id));
    std::iter::once((None, "Original"))
        .chain(
            presets
                .into_iter()
                .map(|(id, preset)| (Some(id), preset.label.as_str())),
        )
        .collect()
}

/// The theme file for `palettes`: `None` when both slots draw the original theme (the app
/// keeps the tokens it launched with), else `theme.json` with each named slot's colours, as
/// `look` draws them, in place of that appearance's.
pub fn theme(palettes: &Palettes, look: Look) -> Option<String> {
    let light = drawn(palettes.light.as_deref(), Appearance::Light);
    let dark = drawn(palettes.dark.as_deref(), Appearance::Dark);
    if light.is_none() && dark.is_none() {
        return None;
    }
    let mut base: Value = serde_json::from_str(BASE_THEME).ok()?;
    let vars = base.get_mut("cssVars")?;
    for (slot, appearance, preset) in [
        ("light", Appearance::Light, light),
        ("dark", Appearance::Dark, dark),
    ] {
        if let (Some((_, preset)), Some(Value::Object(colors))) = (preset, vars.get_mut(slot)) {
            match look {
                Look::Catalog => overlay(colors, preset),
                Look::TerminalDefault => terminal_default(colors, appearance),
            }
        }
    }
    serde_json::to_string(&base).ok()
}

fn overlay(colors: &mut Map<String, Value>, preset: &Preset) {
    for (token, role) in ROLES {
        let value = if role.starts_with('#') {
            Some((*role).to_owned())
        } else {
            preset.roles.get(*role).cloned()
        };
        if let Some(value) = value {
            colors.insert((*token).to_owned(), Value::String(value));
        }
    }
}

/// The ink, fade and ground a terminal's default colours are drawn from in `appearance`: NSH
/// draws a colour matching the page's foreground as the terminal's own foreground, a mid grey
/// as a fade of it, and a fill the colour of the page as no fill at all.
pub const fn terminal_default_colours(appearance: Appearance) -> [&'static str; 3] {
    match appearance {
        Appearance::Light => ["#000000", "#808080", "#ffffff"],
        Appearance::Dark => ["#ffffff", "#808080", "#000000"],
    }
}

fn terminal_default(colors: &mut Map<String, Value>, appearance: Appearance) {
    let [ink, quiet, ground] = terminal_default_colours(appearance);
    for (key, value) in colors.iter_mut() {
        let key = key.as_str();
        let colour = if FILLS.contains(&key) {
            ground
        } else if QUIET.contains(&key) {
            quiet
        } else {
            ink
        };
        *value = Value::String(colour.to_owned());
    }
}

/// What the diagram viewer's page is told to draw with (`screens/artifacts/diagram/view.html`):
/// the app's appearance, so it matches the app whatever the device shows, and the roles of
/// that slot's palette, or `null` while the slot draws the original theme (the viewer's own
/// colours then).
pub fn viewer_look(palettes: &Palettes, dark: bool) -> String {
    let appearance = if dark {
        Appearance::Dark
    } else {
        Appearance::Light
    };
    let roles = drawn(palettes.slot(appearance), appearance)
        .and_then(|(_, preset)| serde_json::to_value(&preset.roles).ok())
        .unwrap_or(Value::Null);
    serde_json::json!({ "dark": dark, "roles": roles }).to_string()
}

#[cfg(test)]
#[path = "palette_tests.rs"]
mod tests;
