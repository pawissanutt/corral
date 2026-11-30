//! Settings' appearance editor (`model::appearance`): an edit changes `app.palettes` and
//! `app.reading` at once, so every open view redraws in it, while `prior` keeps what was there
//! before. Storage is written only when no change is unapplied (`state::palette`,
//! `state::reading`), so Apply stores the shown look, Cancel puts back the prior one, and a
//! restart before either keeps what was last applied.

use nsh_core::prelude::*;

use super::AppState;
use crate::model::appearance::{self, Prior};
use crate::model::reading::{self, MarkdownStyle};
use crate::model::theme_catalog::Appearance;

/// The editor's state, kept over a redraw of the shell (a palette change builds the shell
/// again).
#[derive(Clone, Copy)]
pub struct Editor {
    /// What showed before the first unapplied change; None while nothing is unapplied.
    pub prior: Signal<Option<Prior>>,
    /// The phrase being typed.
    pub entry: Signal<String>,
    /// Why the typed phrase was refused.
    pub problem: Signal<Option<&'static str>>,
}

impl Editor {
    pub(super) fn new() -> Self {
        Self {
            prior: signal(None),
            entry: signal(String::new()),
            problem: signal(None),
        }
    }

    /// Whether storage waits for Apply; read tracked by the storing effects.
    pub fn editing(&self) -> bool {
        self.prior.with(Option::is_some)
    }
}

impl AppState {
    /// Remembers what shows now, before the first unapplied change.
    fn begin_edit(&self) {
        if self.appearance.prior.with_untracked(Option::is_none) {
            self.appearance.prior.set(Some(Prior {
                palettes: self.palettes.get_untracked(),
                reading: self.reading.get_untracked(),
            }));
        }
    }

    pub fn edit_palette(&self, slot: Appearance, id: Option<&str>) {
        self.begin_edit();
        self.set_palette(slot, id);
    }

    pub fn edit_markdown(&self, style: MarkdownStyle) {
        self.begin_edit();
        self.set_markdown_style(style);
    }

    pub fn edit_cues(&self, on: bool) {
        self.begin_edit();
        self.set_review_cues(on);
    }

    /// Adds the typed phrase, clearing the field, or says why it cannot be added.
    pub fn edit_add_phrase(&self) {
        let typed = self.appearance.entry.get_untracked();
        let refused = self
            .reading
            .with_untracked(|choice| reading::add_phrase(&choice.phrases, &typed).err());
        if let Some(problem) = refused {
            self.appearance.problem.set(Some(problem.sentence()));
            return;
        }
        self.begin_edit();
        if self.add_phrase(&typed).is_ok() {
            self.appearance.entry.set(String::new());
            self.appearance.problem.set(None);
        }
    }

    pub fn edit_remove_phrase(&self, at: usize) {
        self.begin_edit();
        self.remove_phrase(at);
    }

    /// Proposes the defaults; like any edit, they are stored only by Apply.
    pub fn reset_appearance(&self) {
        self.begin_edit();
        let defaults = appearance::defaults();
        batch(|| self.show(defaults));
    }

    /// Stores what shows now.
    pub fn apply_appearance(&self) {
        self.appearance.prior.set(None);
    }

    /// Puts back what showed before the first unapplied change.
    pub fn cancel_appearance(&self) {
        let Some(prior) = self.appearance.prior.get_untracked() else {
            return;
        };
        batch(|| {
            self.show(prior);
            self.appearance.prior.set(None);
            self.appearance.problem.set(None);
        });
    }

    /// Draws `look`, touching only what differs, so an unchanged palette redraws nothing.
    fn show(&self, look: Prior) {
        if self.palettes.with_untracked(|now| *now != look.palettes) {
            self.palettes.set(look.palettes);
        }
        if self.reading.with_untracked(|now| *now != look.reading) {
            self.reading.set(look.reading);
        }
    }
}
