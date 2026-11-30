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
    /// Where Settings › General's body is scrolled on desktop and in a terminal.
    pub offset: Signal<f32>,
    /// The offset to return to once the shell is built again in a palette's new tokens.
    pub restore: Signal<Option<f32>>,
    /// The control to focus once the editor is built again (`ui::kit::refocus`).
    pub refocus: Signal<Option<String>>,
}

impl Editor {
    pub(super) fn new() -> Self {
        Self {
            prior: signal(None),
            entry: signal(String::new()),
            problem: signal(None),
            offset: signal(0.0),
            restore: signal(None),
            refocus: signal(None),
        }
    }

    /// Whether storage waits for Apply; read tracked by the storing effects.
    pub fn editing(&self) -> bool {
        self.prior.with(Option::is_some)
    }
}

impl AppState {
    /// What shows now.
    fn look(&self) -> Prior {
        Prior {
            palettes: self.palettes.get_untracked(),
            reading: self.reading.get_untracked(),
        }
    }

    /// Keeps General's scroll offset for the body a palette or Markdown change builds again.
    fn keep_place(&self) {
        self.appearance
            .restore
            .set(Some(self.appearance.offset.get_untracked()));
    }

    /// Shows `change` applied to what shows now. A change that changes nothing starts no
    /// unapplied edit, so the palette's commands keep storing at once.
    fn edit(&self, change: impl FnOnce(&mut Prior)) {
        let now = self.look();
        let mut next = now.clone();
        change(&mut next);
        if next == now {
            return;
        }
        if next.palettes != now.palettes || next.reading.markdown != now.reading.markdown {
            self.keep_place();
        }
        if self.appearance.prior.with_untracked(Option::is_none) {
            self.appearance.prior.set(Some(now));
        }
        batch(|| self.show(next));
    }

    pub fn edit_palette(&self, slot: Appearance, id: Option<&str>) {
        self.edit(|look| look.palettes.set(slot, id.map(str::to_owned)));
    }

    pub fn edit_markdown(&self, style: MarkdownStyle) {
        self.edit(|look| look.reading.markdown = style);
    }

    pub fn edit_cues(&self, on: bool) {
        self.edit(|look| look.reading.cues = on);
    }

    /// Adds the typed phrase, clearing the field, or says why it cannot be added.
    pub fn edit_add_phrase(&self) {
        let typed = self.appearance.entry.get_untracked();
        let added = self
            .reading
            .with_untracked(|choice| reading::add_phrase(&choice.phrases, &typed));
        match added {
            Ok(phrases) => {
                self.edit(|look| look.reading.phrases = phrases);
                self.appearance.entry.set(String::new());
                self.appearance.problem.set(None);
            }
            Err(problem) => self.appearance.problem.set(Some(problem.sentence())),
        }
    }

    pub fn edit_remove_phrase(&self, at: usize) {
        self.edit(|look| {
            if at < look.reading.phrases.len() {
                look.reading.phrases.remove(at);
            }
        });
    }

    /// Proposes the defaults; like any edit, they are stored only by Apply.
    pub fn reset_appearance(&self) {
        self.edit(|look| *look = appearance::defaults());
    }

    /// Stores what shows now.
    pub fn apply_appearance(&self) {
        self.appearance.prior.set(None);
    }

    /// Puts back what showed before the first unapplied change, and drops a phrase being typed.
    pub fn cancel_appearance(&self) {
        let Some(prior) = self.appearance.prior.get_untracked() else {
            return;
        };
        self.keep_place();
        batch(|| {
            self.show(prior);
            self.appearance.prior.set(None);
            self.appearance.entry.set(String::new());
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
