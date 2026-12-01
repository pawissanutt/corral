//! New from preset: four starting Pi profiles (Fast explorer, Implementer, Deep reviewer,
//! Read-only tracer), each added to the draft as an ordinary profile the owner edits before
//! Save. A preset's model gives way to one the draft already runs (the same model, else one of
//! its provider, else one at its effort), so a preset does not name a login the workspace
//! lacks; its capability set is named only when the draft has a set of that name, else the
//! profile shows the no-set warning. The menu's rows are `btn-config-profile-preset-<slug>`,
//! its trigger `btn-config-profile-presets`.

use nsh_base::{menu, menu_item};
use nsh_core::prelude::*;
use toml_edit::{DocumentMut, Item};

use crate::model::Form;
use crate::model::effect::Effect;
use crate::model::settings::document::{self, Path};
use crate::model::settings::editor::{Edit, Part};
use crate::model::settings::kinds::{Catalog, Kind};
use crate::model::settings::profiles::{self, Taken};
use crate::state::AppState;
use crate::ui::kit::button::menu_trigger;
use crate::ui::kit::overlay::counted;
use crate::ui::term;
use crate::ui::tokens::{FONT_TEXT, Token, color};

/// One starting profile.
pub(super) struct Preset {
    pub slug: &'static str,
    pub title: &'static str,
    pub note: &'static str,
    model: &'static str,
    effort: &'static str,
    config: &'static str,
    description: &'static str,
}

pub(super) const PRESETS: [Preset; 4] = [
    Preset {
        slug: "fast-explorer",
        title: "Fast explorer",
        note: "Quick read-only exploration child",
        model: "openai-codex/gpt-6-luna",
        effort: "low",
        config: "readonly",
        description: "Fast read-only explorer for delegation",
    },
    Preset {
        slug: "implementer",
        title: "Implementer",
        note: "Balanced task worker with the coding set",
        model: "openai-codex/gpt-6.2-sol",
        effort: "medium",
        config: "coding",
        description: "Implements bounded tasks",
    },
    Preset {
        slug: "deep-reviewer",
        title: "Deep reviewer",
        note: "High-effort review before landing",
        model: "anthropic/claude-opus-5-5",
        effort: "high",
        config: "readonly",
        description: "Thorough reviewer for risky diffs",
    },
    Preset {
        slug: "readonly-tracer",
        title: "Read-only tracer",
        note: "Traces requests without writing",
        model: "openai-codex/gpt-6-luna",
        effort: "medium",
        config: "readonly",
        description: "Bounded read-only tracing",
    },
];

impl Preset {
    /// The keys the preset's profile sets in `doc`'s workspace, in the order they are written.
    fn values(&self, doc: &DocumentMut) -> Vec<(&'static str, String)> {
        let mut values = vec![
            ("harness", "pi".to_owned()),
            ("model", self.model_in(doc)),
            ("effort", self.effort.to_owned()),
        ];
        if document::names(doc, "configs")
            .iter()
            .any(|name| name == self.config)
        {
            values.push(("config", self.config.to_owned()));
        }
        values.push(("description", self.description.to_owned()));
        values
    }

    /// The preset's model when the draft runs it or runs nothing on Pi; else a Pi model the
    /// draft names of the same provider, then one at the preset's effort.
    fn model_in(&self, doc: &DocumentMut) -> String {
        let kinds = Catalog::of(Some(doc), None);
        let text = |name: &str, key: &str| {
            document::get(doc, &Path::entry("profiles", name, key))
                .and_then(Item::as_str)
                .map(str::to_owned)
        };
        let run: Vec<(String, Option<String>)> = document::names(doc, "profiles")
            .into_iter()
            .filter(|name| kinds.profile(name) == Some(Kind::Pi))
            .filter_map(|name| Some((text(&name, "model")?, text(&name, "effort"))))
            .filter(|(model, _)| !model.trim().is_empty())
            .collect();
        let provider = |model: &str| {
            model
                .split_once('/')
                .map(|(provider, _)| provider.to_owned())
        };
        let own = provider(self.model);
        let at_effort =
            |(_, effort): &&(String, Option<String>)| effort.as_deref() == Some(self.effort);
        let same = |(model, _): &&(String, Option<String>)| own.is_some() && provider(model) == own;
        if run.is_empty() || run.iter().any(|(model, _)| model == self.model) {
            return self.model.to_owned();
        }
        run.iter()
            .filter(same)
            .find(at_effort)
            .or_else(|| run.iter().find(same))
            .or_else(|| run.iter().find(at_effort))
            .map_or_else(|| self.model.to_owned(), |(model, _)| model.clone())
    }
}

/// Adds the preset's profile to the draft under a free name and shows it, its model field
/// taking the focus.
fn add(app: AppState, preset: &'static Preset) {
    app.reduce(app.settings, move |state, feed, _, _| {
        let view = state.config.view();
        let Ok(doc) = document::parse(&view) else {
            return Vec::new();
        };
        let name = profiles::free_name(&Taken::read(&view, feed), preset.slug);
        state.config.profile_query.clear();
        let mut effects = state.edit_config(Edit::AddEntry(Part::Profiles, name.clone()));
        for (key, value) in preset.values(&doc) {
            effects
                .extend(state.edit_config(Edit::Text(Path::entry("profiles", &name, key), value)));
        }
        state.config.added = Some(Path::entry("profiles", &name, "model"));
        effects.push(Effect::Toast(format!(
            "Draft profile {name} added from {}. Edit it before saving.",
            preset.title
        )));
        effects
    });
}

/// New from preset: a menu of the presets, each with what it is for.
pub(super) fn menu_button(app: AppState) -> AnyElement {
    let form = app.form;
    let phone = form == Form::Phone;
    let item = |preset: &'static Preset| {
        let words = |words: &'static str, token: Token, size: f32| {
            text(words)
                .number_of_lines(1u32)
                .text_color(color(token))
                .when(form != Form::Terminal, |words| {
                    words.font_family(FONT_TEXT).text_size(px(size))
                })
        };
        let content = match form {
            Form::Terminal => view().px(term::cells(1.0)),
            _ => view()
                .py(px(if phone { 8.0 } else { 5.0 }))
                .px(px(if phone { 18.0 } else { 12.0 })),
        }
        .test_id(&format!("btn-config-profile-preset-{}", preset.slug))
        .child(words(
            preset.title,
            Token::Ink,
            if phone { 16.0 } else { 12.5 },
        ))
        .child(words(
            preset.note,
            Token::Ink3,
            if phone { 13.0 } else { 11.5 },
        ));
        menu_item()
            .accessibility_label(preset.title)
            .on_select(move || add(app, preset))
            .cursor_pointer()
            .hover(|s| s.bg(color(Token::Hover)))
            .focus(|s| s.bg(color(Token::Hover)))
            .child(content)
    };
    menu()
        .popup_style(move |s| {
            let s = s
                .bg(color(Token::Surface))
                .border_1()
                .border_color(color(Token::Rule2));
            match form {
                Form::Desktop => s
                    .min_w(px(240.0))
                    .py(px(4.0))
                    .rounded(px(8.0))
                    .shadow_lg()
                    .shadow_color(color(Token::Shell)),
                Form::Phone => s.rounded_t(px(14.0)).pt(px(8.0)).pb(px(24.0)),
                Form::Terminal => s.min_w(term::cells(36.0)),
            }
        })
        .backdrop_style(|s| s.bg(color(Token::Shell).opacity(0.5)))
        .on_open_change(counted(app))
        .trigger(menu_trigger(
            app,
            profiles::PRESETS,
            profiles::PRESETS,
            "btn-config-profile-presets",
        ))
        .children(PRESETS.iter().map(item))
        .into_element()
}

#[cfg(test)]
#[path = "presets_tests.rs"]
mod tests;
