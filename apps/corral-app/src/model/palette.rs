//! Named palettes over the app's own theme: which catalog preset fills the light and the dark
//! appearance slot, and the theme file that results. Pure; `state` applies it with NSH.
//!
//! The appearance (System, Light, Dark) stays the separate `ThemeChoice`: System follows the
//! device and draws the slot of its appearance, Light and Dark draw their slot whatever the
//! device shows. An empty slot is the app's original `theme.json`, so an owner who never picks
//! a palette keeps exactly the look they had.

use serde_json::{Map, Value};

use crate::model::reading::MarkdownStyle;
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
    ("accent-ink", "accent"),
    ("accent-bg", "selection_background"),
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
    ("surface-user", "surface_user"),
    ("shell", "shell_background"),
    ("shell-ink", "shell_text"),
    ("shell-ink-2", "shell_secondary"),
    ("shell-sel", "shell_selection"),
    ("shell-hover", "shell_selection"),
    ("shell-rule", "shell_border"),
    ("shell-accent", "accent"),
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
    // The shell preserves status colours across named palettes because both light and dark
    // presets maintain AA contrast on their matching shell ground.
    ("shell-focus", "shell_focus"),
    ("shell-ok", "success"),
    ("shell-held", "warning"),
    ("shell-you", "warning"),
    ("shell-fail", "error"),
    ("shell-on-fail", "background"),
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
    ("fail-wash", "error"),
    // Written Markdown as Quiet draws it: the body's ink and rules, links in the focus colour,
    // inline code on the key fill. Colorful replaces these with `COLORFUL`.
    ("md-heading", "text"),
    ("md-link", "focus"),
    ("md-quote", "text"),
    ("md-quote-rule", "border_strong"),
    ("md-bullet", "secondary_text"),
    ("md-rule", "border"),
    ("md-code-ink", "text"),
    ("md-code-bg", "surface_key"),
    // A fenced code block's surface, its plain code and its syntax roles.
    ("code-bg", "code_background"),
    ("code-ink", "code_text"),
    ("syn-comment", "syntax_comment"),
    ("syn-keyword", "syntax_keyword"),
    ("syn-function", "syntax_function"),
    ("syn-variable", "syntax_variable"),
    ("syn-string", "syntax_string"),
    ("syn-number", "syntax_number"),
    ("syn-type", "syntax_type"),
    ("syn-operator", "syntax_operator"),
    ("syn-punctuation", "syntax_punctuation"),
    // Review cue labels' ink and the personal phrase mark's pair.
    ("cue-decision", "review_decision"),
    ("cue-warning", "review_warning"),
    ("cue-blocker", "review_blocker"),
    ("cue-next-step", "review_next_step"),
    ("mark-bg", "personal_mark_background"),
    ("mark-ink", "personal_mark_text"),
];

/// Written Markdown as Colorful draws it: the catalog's Markdown accents in place of the
/// body's ink.
const COLORFUL: &[(&str, &str)] = &[
    ("md-heading", "markdown_heading"),
    ("md-link", "markdown_link"),
    ("md-quote", "markdown_quote"),
    ("md-quote-rule", "markdown_quote"),
    ("md-bullet", "markdown_bullet"),
    ("md-rule", "markdown_rule"),
    ("md-code-ink", "markdown_inline_code_text"),
    ("md-code-bg", "markdown_inline_code_background"),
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
    "accent-bg",
    "sidebar",
    "sidebar-accent",
    "selection",
    "bg-sunk",
    "surface",
    "surface-2",
    "surface-user",
    "shell",
    "shell-sel",
    "shell-hover",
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
    "fail-wash",
    "md-code-bg",
    "code-bg",
    "mark-bg",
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
    "md-quote-rule",
    "md-bullet",
    "md-rule",
    "syn-comment",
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

/// How the shell (sidebar and top bar) is coloured when the light appearance is active.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShellTone {
    /// Follow the active light theme or preset (light shell on light presets).
    #[default]
    Match,
    /// Keep the dark slot's shell colours even when Light appearance is active.
    Dark,
}

impl ShellTone {
    pub fn parse(stored: Option<&str>) -> Self {
        match stored.map(str::trim) {
            Some("dark") => Self::Dark,
            _ => Self::Match,
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Match => "match",
            Self::Dark => "dark",
        }
    }
}

/// Shell and sidebar tokens copied from the dark slot onto the light slot when `ShellTone::Dark`
/// is chosen.
const SHELL_KEYS: &[&str] = &[
    "sidebar",
    "sidebar-foreground",
    "sidebar-accent",
    "sidebar-accent-foreground",
    "sidebar-border",
    "shell",
    "shell-ink",
    "shell-ink-2",
    "shell-sel",
    "shell-hover",
    "shell-rule",
    "shell-accent",
    "shell-focus",
    "shell-ok",
    "shell-held",
    "shell-you",
    "shell-fail",
    "shell-on-fail",
    "shell-control-focus",
];

/// The preset chosen for each appearance slot, as stored: `None` is the original theme. A
/// stored ID is kept as written, even one this build does not know, so a newer build's choice
/// survives a downgrade; drawing falls back without rewriting it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Palettes {
    pub light: Option<String>,
    pub dark: Option<String>,
    pub light_shell: ShellTone,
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

/// The theme file for `palettes` and `markdown`: `None` when both slots draw the original
/// theme with Quiet Markdown (the app keeps the tokens it launched with), else `theme.json`
/// with each named slot's colours, as `look` draws them, in place of that appearance's. A slot
/// left original under Colorful Markdown takes only the Markdown accents of the catalog's
/// default preset for its appearance (Corral's own), the rest of it untouched.
pub fn theme(palettes: &Palettes, look: Look, markdown: MarkdownStyle) -> Option<String> {
    let light = drawn(palettes.light.as_deref(), Appearance::Light);
    let dark = drawn(palettes.dark.as_deref(), Appearance::Dark);
    let colorful = markdown == MarkdownStyle::Colorful;
    if light.is_none() && dark.is_none() && !colorful && palettes.light_shell == ShellTone::Match {
        return None;
    }
    let mut base: Value = serde_json::from_str(BASE_THEME).ok()?;
    let vars = base.get_mut("cssVars")?;
    for (slot, appearance, preset) in [
        ("light", Appearance::Light, light),
        ("dark", Appearance::Dark, dark),
    ] {
        let Some(Value::Object(colors)) = vars.get_mut(slot) else {
            continue;
        };
        match (preset, look) {
            (Some((_, preset)), Look::Catalog) => {
                overlay(colors, preset, ROLES);
                if colorful {
                    overlay(colors, preset, COLORFUL);
                }
            }
            (Some(_), Look::TerminalDefault) => terminal_default(colors, appearance),
            (None, _) if colorful => {
                if let Some((_, preset)) = theme_catalog::catalog()
                    .ok()
                    .and_then(|catalog| catalog.resolve(None, appearance))
                {
                    overlay(colors, preset, COLORFUL);
                }
            }
            (None, _) => {}
        }
    }
    if palettes.light_shell == ShellTone::Dark && look == Look::Catalog {
        let dark_shell: Vec<(&str, Value)> = vars
            .get("dark")
            .and_then(Value::as_object)
            .map(|dark_map| {
                SHELL_KEYS
                    .iter()
                    .filter_map(|&key| dark_map.get(key).cloned().map(|val| (key, val)))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(Value::Object(light_map)) = vars.get_mut("light") {
            for (key, val) in dark_shell {
                light_map.insert(key.to_owned(), val);
            }
        }
    }
    serde_json::to_string(&base).ok()
}

fn overlay(colors: &mut Map<String, Value>, preset: &Preset, roles: &[(&str, &str)]) {
    for (token, role) in roles {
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
/// while the app's slot names a palette, the app's appearance and that palette's roles; while
/// it draws the original theme, nothing (`{}`), so the viewer keeps its own colours in the
/// device's appearance exactly as before palettes.
pub fn viewer_look(palettes: &Palettes, dark: bool) -> String {
    let appearance = if dark {
        Appearance::Dark
    } else {
        Appearance::Light
    };
    drawn(palettes.slot(appearance), appearance)
        .and_then(|(_, preset)| serde_json::to_value(&preset.roles).ok())
        .map_or_else(
            || serde_json::json!({}),
            |roles| serde_json::json!({ "dark": dark, "roles": roles }),
        )
        .to_string()
}

/// Four sRGB swatch dots (`[background, surface, accent, success]`) for a palette choice in the
/// Appearance picker. `None` returns the built-in Corral theme's swatches for `appearance`.
pub fn swatch(id: Option<&str>, appearance: Appearance) -> [u32; 4] {
    if let Some((_, preset)) = drawn(id, appearance) {
        let pick = |role: &str, fallback: u32| {
            preset
                .roles
                .get(role)
                .and_then(|hex| u32::from_str_radix(hex.trim_start_matches('#'), 16).ok())
                .unwrap_or(fallback)
        };
        return [
            pick("background", 0x0f161c),
            pick("surface", 0x161e26),
            pick("accent", 0x71b3ff),
            pick("success", 0x71d790),
        ];
    }
    match appearance {
        Appearance::Light => [0xeff3f6, 0xfdfeff, 0x0052b7, 0x006a29],
        Appearance::Dark => [0x0f161c, 0x161e26, 0x71b3ff, 0x71d790],
    }
}

#[cfg(test)]
#[path = "palette_tests.rs"]
mod tests;
