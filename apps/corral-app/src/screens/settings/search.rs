//! Settings search (`state/settings_search.rs`): the field and its hits, each "Section › Field"
//! with the key in mono. Desktop and web: atop the sidebar's Settings sections, the hits in
//! their place while a query is typed. Phone: a row atop the Settings list, the hits in the
//! groups' place. A terminal, or a desktop whose sidebar is folded: in the page's place (`/`
//! opens it). From the field ↑ ↓ move the highlight, Enter opens it, Escape closes; a press
//! opens a hit. A hit opens its field focused, or its section. IDs: `field-settings-search`,
//! `settings-hits`, `settings-hit-<n>`, `settings-search` (the search in the page's place) and
//! its `btn-settings-search-close`.

use nsh_core::element::color as for_appearance;
use nsh_core::keymap::When;
use nsh_core::prelude::*;

use super::parts::{button_row, cell, frame, mono_cell};
use crate::model::Form;
use crate::model::settings::search::Hit;
use crate::state::AppState;
use crate::ui::composer::copyable_input;
use crate::ui::icons::{Icon, icon};
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::kit::rows::list_row_tall;
use crate::ui::term;
use crate::ui::tokens::{FONT_TEXT, Token, color, text_size};

const LABEL: &str = "Search settings";

/// What the search is drawn on: the sidebar's shell, or the page.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ground {
    Shell,
    Page,
}

impl Ground {
    /// Words, faint words, and the field's outline and its focused outline.
    const fn inks(self) -> (Token, Token, Token, Token) {
        match self {
            Ground::Shell => (
                Token::ShellInk,
                Token::ShellInk2,
                Token::ShellRule,
                Token::ShellControlFocus,
            ),
            Ground::Page => (Token::Ink, Token::Ink3, Token::Rule2, Token::Focus),
        }
    }
}

/// The desktop sidebar under Settings: the field, then the hits while a query is typed, else
/// the `sections`.
pub fn sidebar(app: AppState, sections: impl Fn() -> AnyElement + 'static) -> AnyElement {
    over(app, Ground::Shell, sections)
}

/// The phone's Settings list: the search row, then the hits while a query is typed, else the
/// `groups`.
pub fn phone_root(app: AppState, groups: impl Fn() -> AnyElement + 'static) -> AnyElement {
    over(app, Ground::Page, groups)
}

fn over(app: AppState, ground: Ground, rest: impl Fn() -> AnyElement + 'static) -> AnyElement {
    let searching = computed(move || {
        app.settings_search
            .query
            .with(|query| !query.trim().is_empty())
    });
    let inset = if app.form == Form::Phone { 16.0 } else { 0.0 };
    let body = dynamic(move || {
        if searching.get() {
            untracked(|| view().px(px(inset)).child(hits(app, ground)).into_element())
        } else {
            untracked(&rest)
        }
    });
    if ground == Ground::Shell {
        return view()
            .flex_1()
            .min_h(px(0.0))
            .flex_col()
            .gap(px(6.0))
            .child(view().flex_shrink_0().child(field(app, ground)))
            .child(scroll().flex_1().min_h(px(0.0)).child(body))
            .into_element();
    }
    view()
        .gap(px(6.0))
        .child(view().px(px(inset)).child(field(app, ground)))
        .child(body)
        .into_element()
}

/// The search in the page's place: a terminal's `/`, a folded sidebar's.
pub fn panel(app: AppState) -> AnyElement {
    let close = button(
        app,
        "Close",
        ButtonKind::Quiet,
        "btn-settings-search-close",
        move || app.close_settings_search(),
    );
    view()
        .test_id("settings-search")
        .min_w(px(0.0))
        .child(frame(
            app,
            LABEL,
            12.0,
            vec![
                field(app, Ground::Page),
                super::parts::space(app, 8.0),
                hits(app, Ground::Page),
                super::parts::space(app, 8.0),
                button_row(app, vec![close]),
            ],
        ))
        .into_element()
}

/// The field. While it has the keyboard focus ↑ ↓ move the highlight, Enter opens the hit and
/// Escape closes the search; it takes the focus when the search is summoned.
fn field(app: AppState, ground: Ground) -> AnyElement {
    let form = app.form;
    let search = app.settings_search;
    let handle = element_ref();
    let focused = signal(false);
    effect(move || {
        if !focused.get() {
            return;
        }
        let walking = KeyOptions {
            when: When::Always,
            repeat: true,
            ..KeyOptions::default()
        };
        for key in ["up", "down"] {
            on_key_with(key, walking, move |_| app.walk_settings_hits(key));
        }
        let once = KeyOptions {
            when: When::Always,
            ..KeyOptions::default()
        };
        on_key_with("enter", once, move |_| app.open_settings_hit());
        on_key_with("escape", once, move |_| app.close_settings_search());
    });
    effect(move || {
        if search.summoned.get() {
            untracked(|| search.summoned.set(false));
            after_answer(move || handle.focus());
        }
    });
    let (ink, faint, rule, focus) = ground.inks();
    let entry = copyable_input(app, Some(handle), move || search.query.get())
        .test_id("field-settings-search")
        .label(LABEL)
        .placeholder(LABEL)
        .on_change(move |typed: &str| app.search_settings(typed.to_owned()))
        .on_focus(move || {
            focused.set(true);
            search.typing.set(true);
        })
        .on_blur(move || {
            focused.set(false);
            search.typing.set(false);
        })
        .auto_correct(false)
        .auto_capitalize(AutoCapitalize::None)
        .flex_1()
        .min_w(px(0.0))
        .text_color(color(ink))
        .placeholder_color(move || for_appearance(color(faint)))
        .caret_color(move || for_appearance(color(ink)))
        .selection_color(move || for_appearance(color(Token::Sel)))
        .bg(AdaptiveColor::TRANSPARENT);
    if form == Form::Terminal {
        return entry
            .h(term::rows(1.0))
            .px(term::cells(1.0))
            .border_1()
            .border_color(color(rule))
            .focus(move |s| s.border_color(color(focus)))
            .into_element();
    }
    let (height, size, radius) = if form == Form::Phone {
        (40.0, 16.0, 10.0)
    } else {
        (30.0, text_size(form), 6.0)
    };
    view()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .h(px(height))
        .px(px(10.0))
        .rounded(px(radius))
        .border_1()
        .border_color(color(rule))
        .focus_within(move |s| s.border_color(color(focus)))
        .child(icon(Icon::Search, 14.0, color(faint)))
        .child(
            entry
                .h(px(height))
                .font_family(FONT_TEXT)
                .text_size(px(size)),
        )
        .into_element()
}

/// The hits for the query, the highlighted one selected; a line when none matches.
fn hits(app: AppState, ground: Ground) -> AnyElement {
    let found = computed(move || app.settings_hits());
    let (_, faint, _, _) = ground.inks();
    dynamic(move || {
        let found = found.get();
        untracked(move || {
            if found.is_empty() {
                let query = app.settings_search.query;
                return text(move || {
                    format!(
                        "No setting matches “{}”.",
                        query.with(|q| q.trim().to_owned())
                    )
                })
                .text_color(color(faint))
                .into_element();
            }
            view()
                .test_id("settings-hits")
                .role(AccessibilityRole::List)
                .min_w(px(0.0))
                .children(
                    found
                        .into_iter()
                        .enumerate()
                        .map(|(at, hit)| hit_row(app, at, hit, ground)),
                )
                .into_element()
        })
    })
    .into_element()
}

/// One hit: "Section › Field" over its key in mono (beside it in a terminal's one row).
fn hit_row(app: AppState, at: usize, hit: Hit, ground: Ground) -> AnyElement {
    let (ink, faint, _, _) = ground.inks();
    let Hit {
        section,
        title,
        key,
        home,
        ..
    } = hit;
    let words = format!("{section} › {title}");
    let shown = key.to_string();
    let content = if app.form == Form::Terminal {
        view()
            .flex_row()
            .flex_1()
            .min_w(px(0.0))
            .child(cell(app, words.clone(), ink, false).number_of_lines(1u32))
            .children((!shown.is_empty()).then(|| term::space(2.0)))
            .children(
                (!shown.is_empty())
                    .then(|| mono_cell(app, shown.clone(), faint).number_of_lines(1u32)),
            )
    } else {
        view()
            .flex_1()
            .min_w(px(0.0))
            .gap(px(1.0))
            .child(cell(app, words.clone(), ink, false))
            .children((!shown.is_empty()).then(|| mono_cell(app, shown.clone(), faint)))
    };
    list_row_tall(
        app,
        words,
        format!("settings-hit-{at}"),
        move || app.settings_search.at.get() == at,
        move || app.open_setting(home, key.clone()),
        vec![content.into_element()],
    )
}
