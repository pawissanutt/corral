//! Settings' appearance editor (`model::appearance`): an edit changes `app.palettes` and
//! `app.reading` at once, so every open view redraws in it, while `prior` keeps what was there
//! before. Storage is written only when no change is unapplied (`state::palette`,
//! `state::reading`), so Apply stores the shown look, Cancel puts back the prior one, and a
//! restart before either keeps what was last applied. A Theme choice made meanwhile joins the
//! edit, and either palette slot can be shown for a look without touching Theme.

use nsh_core::prelude::*;

use super::AppState;
use crate::model::appearance::{self, Density, Prior};
use crate::model::nav::ThemeChoice;
use crate::model::palette::ShellTone;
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
    /// The appearance slot drawn for a look in place of the one Theme picks; never stored,
    /// and dropped by Apply, Cancel and a Theme choice.
    pub viewing: Signal<Option<Appearance>>,
    /// How many editors are mounted; a slot shown for a look ends when none is.
    pub shown: Signal<u32>,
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
            viewing: signal(None),
            shown: signal(0),
        }
    }

    /// Whether storage waits for Apply; read tracked by the storing effects.
    pub fn editing(&self) -> bool {
        self.prior.with(Option::is_some)
    }
}

/// Draws the scheme Theme picks, or the slot shown for a look, and stores Theme when nothing is
/// unapplied. Ends a slot shown for a look once no editor is mounted (Home, the phone's Back), so the
/// app never stays in a slot Theme did not choose with nowhere to undo it.
pub(super) fn install(app: AppState) {
    effect(move || {
        let scheme = match app.appearance.viewing.get() {
            Some(Appearance::Light) => nsh_core::prelude::Appearance::Light,
            Some(Appearance::Dark) => nsh_core::prelude::Appearance::Dark,
            None => super::appearance(app.theme.get()),
        };
        set_color_scheme(scheme);
    });
    // Stored apart from the scheme: a Theme choice joining an unapplied edit waits for Apply.
    effect(move || {
        if !app.appearance.editing() {
            super::remember(super::THEME_KEY, app.theme.get().slug());
        }
    });
    effect(move || {
        if !app.appearance.editing() {
            super::remember(super::DENSITY_KEY, app.density.get().slug());
        }
    });
    effect(move || {
        if app.appearance.shown.get() == 0 && untracked(|| app.appearance.viewing.get().is_some()) {
            untracked(|| app.view_slot(None));
        }
    });
}

impl AppState {
    /// What shows now.
    fn look(&self) -> Prior {
        Prior {
            palettes: self.palettes.get_untracked(),
            reading: self.reading.get_untracked(),
            theme: self.theme.get_untracked(),
            density: self.density.get_untracked(),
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
        self.begin(now);
        batch(|| self.show(next));
        self.settle();
    }

    /// Ends the edit when nothing is unapplied any more (back to what it began with, no slot
    /// shown), so the palette's commands store at once again.
    fn settle(&self) {
        let back = self.appearance.viewing.get_untracked().is_none()
            && self
                .appearance
                .prior
                .with_untracked(|prior| prior.as_ref() == Some(&self.look()));
        if back {
            self.appearance.prior.set(None);
        }
    }

    /// Keeps `now` as what Cancel puts back, unless an edit is already unapplied.
    fn begin(&self, now: Prior) {
        if self.appearance.prior.with_untracked(Option::is_none) {
            self.appearance.prior.set(Some(now));
        }
    }

    /// Draws `slot` (None: the one Theme picks) without changing Theme. Showing a slot opens
    /// an unapplied edit, so Apply and Cancel are there to go back.
    pub fn view_slot(&self, slot: Option<Appearance>) {
        if self.appearance.viewing.get_untracked() == slot {
            return;
        }
        self.begin(self.look());
        self.appearance.viewing.set(slot);
        self.settle();
    }

    /// The Theme choice. While an edit is unapplied it joins that edit: shown at once,
    /// stored by Apply, put back by Cancel. It ends any slot shown for a look.
    pub fn set_theme(&self, choice: ThemeChoice) {
        batch(|| {
            self.appearance.viewing.set(None);
            if self.theme.get_untracked() != choice {
                self.theme.set(choice);
            }
        });
        self.settle();
    }

    pub fn edit_palette(&self, slot: Appearance, id: Option<&str>) {
        self.edit(|look| look.palettes.set(slot, id.map(str::to_owned)));
    }

    pub fn edit_light_shell(&self, tone: ShellTone) {
        self.edit(|look| look.palettes.light_shell = tone);
    }

    pub fn edit_density(&self, density: Density) {
        self.edit(|look| look.density = density);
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
        self.edit(|look| *look = appearance::defaults(look.theme));
    }

    /// Stores what shows now.
    pub fn apply_appearance(&self) {
        batch(|| {
            self.appearance.viewing.set(None);
            self.appearance.prior.set(None);
        });
    }

    /// Puts back what showed before the first unapplied change, and drops a phrase being typed.
    pub fn cancel_appearance(&self) {
        let Some(prior) = self.appearance.prior.get_untracked() else {
            return;
        };
        // Only a palette or Markdown change builds the page again; any other leaves no body
        // to take the offset, which would then move a later visit.
        let now = self.look();
        if now.palettes != prior.palettes || now.reading.markdown != prior.reading.markdown {
            self.keep_place();
        }
        batch(|| {
            self.show(prior);
            self.appearance.viewing.set(None);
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
        if self.theme.get_untracked() != look.theme {
            self.theme.set(look.theme);
        }
        if self.density.get_untracked() != look.density {
            self.density.set(look.density);
        }
    }
}
