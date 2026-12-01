//! Overview's Needs attention: `attention::items` over the draft, one line each, and the button
//! that opens where the fix is: the field its key names, else its section.

use nsh_core::prelude::*;

use super::super::parts::{cell, cell_size};
use crate::model::settings::attention::{self, Item, Severity};
use crate::model::settings::document::{self, Path, Seg};
use crate::model::settings::editor::Part;
use crate::model::settings::form;
use crate::model::settings::labels::Home;
use crate::model::{Form, SettingsSection};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button_with};
use crate::ui::term;
use crate::ui::tokens::{FONT_MONO, Token, color};

/// The items, once corral.toml is read; the parse error while the draft is not TOML.
type Shown = Option<Result<Vec<Item>, String>>;

/// The lines, or the one line that says nothing needs the owner.
pub(super) fn block(app: AppState) -> AnyElement {
    let shown = computed(move || -> Shown {
        app.settings.with(|state| {
            state.config.saved.as_ref()?;
            Some(
                document::parse(&state.config.view())
                    .map(|doc| app.feed.with(|feed| attention::items(&doc, feed))),
            )
        })
    });
    dynamic(move || {
        let shown = shown.get();
        untracked(move || match shown {
            None => cell(app, "Reading corral.toml…", Token::Ink3, false).into_element(),
            Some(Err(error)) => {
                let item = Item {
                    severity: Severity::Problem,
                    text: format!("The draft is not valid TOML: {error}"),
                    key: None,
                    home: Home::File,
                    action: "Open File",
                };
                lines(app, vec![item])
            }
            Some(Ok(items)) if items.is_empty() => line_of(
                app,
                "attention-none",
                mark(app, "✓", Token::Ok, "Done"),
                "Nothing needs you.",
                None,
            ),
            Some(Ok(items)) => lines(app, items),
        })
    })
    .into_element()
}

fn lines(app: AppState, items: Vec<Item>) -> AnyElement {
    view()
        .min_w(px(0.0))
        .gap(if app.form == Form::Terminal {
            term::rows(0.0)
        } else {
            px(2.0)
        })
        .children(items.into_iter().enumerate().map(|(at, item)| {
            let (symbol, ink, spoken) = match item.severity {
                Severity::Problem => ("✗", Token::Fail, "Problem"),
                Severity::Warning => ("!", Token::Held, "Warning"),
                Severity::Info => ("i", Token::Ink3, "Note"),
            };
            let words = item.text.clone();
            let action = button_with(
                app,
                item.action,
                ButtonKind::Ghost,
                ButtonOptions {
                    compact: true,
                    ..ButtonOptions::default()
                },
                format!("btn-attention-{at}"),
                move || open(app, &item),
            );
            line_of(
                app,
                &format!("attention-{at}"),
                mark(app, symbol, ink, spoken),
                &words,
                Some(action),
            )
        }))
        .into_element()
}

/// A severity mark: a glyph of its own shape in its colour, spoken as the severity.
fn mark(app: AppState, symbol: &'static str, ink: Token, spoken: &'static str) -> AnyElement {
    let glyph = text(symbol)
        .label(spoken)
        .font_weight(FontWeight::BOLD)
        .text_color(color(ink))
        .flex_shrink_0();
    match app.form {
        Form::Terminal => glyph.w(term::cells(2.0)),
        form => glyph
            .font_family(FONT_MONO)
            .text_size(px(cell_size(form)))
            .w(px(18.0)),
    }
    .into_element()
}

/// One fact beside its mark, its button at the trailing edge (under it on the phone).
fn line_of(
    app: AppState,
    id: &str,
    mark: AnyElement,
    words: &str,
    action: Option<AnyElement>,
) -> AnyElement {
    let words =
        view()
            .flex_1()
            .min_w(px(0.0))
            .child(cell(app, words.to_owned(), Token::Ink, false));
    let line = view()
        .test_id(id)
        .min_w(px(0.0))
        .flex_row()
        .items_start()
        .gap(if app.form == Form::Terminal {
            term::cells(1.0)
        } else {
            px(8.0)
        })
        .child(mark)
        .child(words);
    match (app.form, action) {
        (_, None) => line.py(px(6.0)).into_element(),
        (Form::Phone, Some(action)) => view()
            .min_w(px(0.0))
            .gap(px(6.0))
            .py(px(8.0))
            .border_b_1()
            .border_b_color(color(Token::Rule))
            .child(line)
            .child(view().flex_row().pl(px(26.0)).child(action))
            .into_element(),
        (_, Some(action)) => line
            .items_center()
            .py(px(4.0))
            .child(view().flex_shrink_0().child(action))
            .into_element(),
    }
}

/// Opens where the item's fix is: its key's field when the form has one, else its section (a
/// file of the set in File; This daemon and the other device and access sections themselves).
fn open(app: AppState, item: &Item) {
    if let Some(key) = item.key.clone().filter(|key| form::locate(key).is_some()) {
        app.act(app.settings, move |state, _| state.show_config(&key));
        return;
    }
    if let Some(name) = item.key.as_ref().and_then(file_name) {
        app.act(app.settings, move |state, _| state.show_file(name));
    }
    match home(item.home) {
        Ok(part) => app.show_part(part),
        Err(section) => app.go_settings(section),
    }
}

/// The file a `file.<name>` key names.
fn file_name(key: &Path) -> Option<String> {
    match key.0.as_slice() {
        [Seg::Key(root), Seg::Key(name)] if root == "file" => Some(name.clone()),
        _ => None,
    }
}

/// A home's part of a Workspace section, else the section that holds it.
fn home(home: Home) -> Result<Part, SettingsSection> {
    Ok(match home {
        Home::Who => Part::Who,
        Home::Profiles => Part::Profiles,
        Home::CapabilitySets => Part::Configs,
        Home::Runtimes => Part::Harnesses,
        Home::TaskRouting => Part::Routing,
        Home::Projects => Part::Projects,
        Home::Automations => Part::Automations,
        Home::Extensions => Part::Extensions,
        Home::Limits => Part::Workspace,
        Home::Artifacts => Part::Artifacts,
        Home::File => Part::File,
        Home::Overview => return Err(SettingsSection::Overview),
        Home::General => return Err(SettingsSection::General),
        Home::Appearance => return Err(SettingsSection::Appearance),
        Home::Notifications => return Err(SettingsSection::Notifications),
        Home::Connection => return Err(SettingsSection::Connection),
        Home::Devices => return Err(SettingsSection::Devices),
        Home::Daemon => return Err(SettingsSection::Daemon),
    })
}
