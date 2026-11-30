//! This device's reading choices (`model::reading`): stored whenever they change. Quiet or
//! Colorful Markdown is drawn through the palette's tokens (`state::palette`); cues and
//! phrases are read by every Markdown view as it lays out its words.

use nsh_core::prelude::*;
use nsh_core::storage::Storage;

use super::AppState;
use crate::model::reading::{self, MarkdownStyle, PhraseError, Reading};

const MARKDOWN_KEY: &str = "corral.reading.markdown";
const CUES_KEY: &str = "corral.reading.cues";
const PHRASES_KEY: &str = "corral.reading.phrases";

/// The choices as this device stored them; none stored is Quiet, cues on and no phrases.
pub(super) fn load() -> Reading {
    Reading {
        markdown: MarkdownStyle::from_slug(Storage::get_item(MARKDOWN_KEY).as_deref()),
        cues: reading::cues_from_slug(Storage::get_item(CUES_KEY).as_deref()),
        phrases: reading::phrases_from_json(Storage::get_item(PHRASES_KEY).as_deref()),
    }
}

/// Stores each change, except while Settings' appearance editor holds it unapplied. A refused
/// write only loses the choice for the next launch.
pub(super) fn install(app: AppState) {
    effect(move || {
        if app.appearance.editing() {
            return;
        }
        let choice = app.reading.get();
        let _ = Storage::set_item(MARKDOWN_KEY, choice.markdown.slug());
        let _ = Storage::set_item(CUES_KEY, reading::cues_slug(choice.cues));
        if let Ok(json) = serde_json::to_string(&choice.phrases) {
            let _ = Storage::set_item(PHRASES_KEY, &json);
        }
    });
}

impl AppState {
    pub fn set_markdown_style(&self, style: MarkdownStyle) {
        if self
            .reading
            .with_untracked(|choice| choice.markdown != style)
        {
            self.reading.update(|choice| choice.markdown = style);
        }
    }

    pub fn set_review_cues(&self, on: bool) {
        if self.reading.with_untracked(|choice| choice.cues != on) {
            self.reading.update(|choice| choice.cues = on);
        }
    }

    /// Adds a personal phrase at the end of the list, or says why it cannot be.
    pub fn add_phrase(&self, entry: &str) -> Result<(), PhraseError> {
        let phrases = self
            .reading
            .with_untracked(|choice| reading::add_phrase(&choice.phrases, entry))?;
        self.reading.update(|choice| choice.phrases = phrases);
        Ok(())
    }

    /// Removes the phrase at `at`.
    pub fn remove_phrase(&self, at: usize) {
        if self
            .reading
            .with_untracked(|choice| at < choice.phrases.len())
        {
            self.reading.update(|choice| {
                choice.phrases.remove(at);
            });
        }
    }
}
