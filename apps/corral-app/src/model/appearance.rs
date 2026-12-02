//! Settings › General's appearance editor: the palettes and reading choices it edits, what
//! they were before the first unapplied change, and the review its preview draws. Pure;
//! held by `state::appearance`, drawn by `screens::settings::appearance`.
//!
//! An edit shows at once across the whole app, so the preview is the real UI; nothing is
//! stored until Apply, and Cancel puts the prior look and words back.

use super::nav::ThemeChoice;
use super::palette::{Palettes, ShellTone};
use super::reading::Reading;
use super::theme_catalog::Appearance;

/// Desktop row and sidebar spacing density on this device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Density {
    #[default]
    Comfortable,
    Compact,
}

impl Density {
    pub fn parse(stored: Option<&str>) -> Self {
        match stored.map(str::trim) {
            Some("compact") => Self::Compact,
            _ => Self::Comfortable,
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Comfortable => "comfortable",
            Self::Compact => "compact",
        }
    }
}

/// What this device drew and read before the editor's first unapplied change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prior {
    pub palettes: Palettes,
    pub reading: Reading,
    /// The Theme choice, which a change made while an edit is unapplied joins it.
    pub theme: ThemeChoice,
    pub density: Density,
}

/// The look a reset proposes: the original theme in both slots, Quiet Markdown, review cues
/// on and no personal phrases. The Theme choice stays as it is.
pub fn defaults(theme: ThemeChoice) -> Prior {
    Prior {
        palettes: Palettes::default(),
        reading: Reading::default(),
        theme,
        density: Density::Comfortable,
    }
}

pub const LIGHT_SHELLS: [(ShellTone, &str); 2] = [
    (ShellTone::Match, "Match theme"),
    (ShellTone::Dark, "Always dark"),
];

pub const LIGHT_SHELL_NOTE: &str = "Use a dark sidebar and top bar while keeping a light canvas.";

pub const DENSITIES: [(Density, &str); 2] = [
    (Density::Comfortable, "Comfortable"),
    (Density::Compact, "Compact"),
];

pub const DENSITY_NOTE: &str = "Adjusts desktop row and sidebar spacing on this device.";

/// Which appearance slot the app draws while the editor is open: the one Theme picks, or
/// either slot shown for a look without changing Theme.
pub const SLOTS: [(Option<Appearance>, &str); 3] = [
    (None, "As Theme"),
    (Some(Appearance::Light), "Light"),
    (Some(Appearance::Dark), "Dark"),
];

/// Under the slot choice.
pub const SLOTS_NOTE: &str = "Shows the whole app in that slot's palette for a look; Theme stays as chosen, and Apply or Cancel goes back to it.";

/// A short review as the app shows one: a heading, a review cue, a link, a file name, a
/// table and a code fence, so every reading choice has something to draw.
pub const SAMPLE_REVIEW: &str = "\
### Review: keep drafts across reconnects

Decision: approve once the retry test passes.

The writer now keeps each draft in `src/state/drafts.rs:42` until the daemon confirms it; \
see [the drafts guide](https://example.com/drafts) for why.

| Check | Result |
|---|---|
| Gate | passed |
| Review | one finding |

```rust
fn keep(draft: &Draft) -> Result<()> {
    store.write(draft.id, &draft.text)?;
    Ok(())
}
```

Next step: rerun the gate on the rebased candidate.
";

/// Under the editor's buttons while a change is unapplied.
pub const UNAPPLIED: &str = "Showing your changes everywhere now. Apply keeps them on this device; Cancel puts back what you had.";

/// Under the preview: what each choice changes.
pub const PREVIEW_NOTE: &str = "The preview draws in the appearance showing now. Personal phrases and review cues mark words only on this device; they never change the text or what is copied.";

/// Under the phrase list when it is empty.
pub const NO_PHRASES: &str =
    "No personal phrases. Add a word or phrase to mark it wherever Markdown is drawn.";

pub const MARKDOWN: [(super::reading::MarkdownStyle, &str); 2] = [
    (super::reading::MarkdownStyle::Quiet, "Quiet"),
    (super::reading::MarkdownStyle::Colorful, "Colorful"),
];

pub const CUES: [(bool, &str); 2] = [(true, "Show"), (false, "Hide")];
