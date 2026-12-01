//! Settings › Help on every form and in every data state: the search field over either the
//! guides (or what the words find) or the section read, with the headings of its guide and its
//! links to other sections. The guides are the app's own (`corral_guides`); nothing here asks
//! corrald, and nothing is fetched to show a section: an image reads as its alt text and an
//! external link opens only when pressed.
//!
//! Test ids: `help-page`, `field-help`, `help-guide-<n>` (the guides, in their order),
//! `help-result-<n>` (what the words find, best first), `help-empty`, `help-reader`,
//! `help-title`, `help-body`, `btn-help-back`, `help-heading-<n>` (the guide's sections, its
//! introduction first), `help-link-<n>` (the section's link `n`, local links only) and
//! `help-build`.

use corral_guides::Section;
use nsh_core::prelude::*;

use super::parts::{button_row, frame, space};
use crate::model::Form;
use crate::model::help::{self, Listing, Reading};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::kit::filters::search_field;
use crate::ui::kit::page::body;
use crate::ui::kit::rows::{list_row, list_row_tall};
use crate::ui::kit::text::{dim, h3, plain};
use crate::ui::tokens::{Token, color};

/// Give each opened section a fresh scroll surface so a followed link starts at its heading.
pub fn page(app: AppState) -> AnyElement {
    let open = computed(move || app.help.with(|state| state.open.clone()));
    dynamic(move || {
        let open = open.get();
        untracked(|| body(app, "help-scroll", content(app, open.as_deref())))
    })
    .into_element()
}

fn content(app: AppState, open: Option<&str>) -> AnyElement {
    let bundle = corral_guides::bundle();
    let content = match open.and_then(|id| help::reading(bundle, id)) {
        Some(reading) => reader(app, &reading),
        None => dynamic(move || {
            let query = app.help.with(|state| state.query.clone());
            untracked(|| list(app, help::listing(bundle, &query), &query))
        })
        .into_element(),
    };
    let parts = vec![
        dim(
            app,
            "Corral's guides, built into this app: they read the same with or without a connection.",
        )
        .into_element(),
        space(app, 10.0),
        search_field(
            app,
            help::FIELD,
            "Search the guides",
            move || app.help.with(|state| state.query.clone()),
            move |typed: &str| app.search_guides(typed),
        ),
        space(app, 8.0),
        content,
        space(app, 12.0),
        dim(app, help::build_line(bundle))
            .test_id("help-build")
            .into_element(),
    ];
    view()
        .test_id("help-page")
        .min_w(px(0.0))
        .child(frame(app, "Help", 12.0, parts))
        .into_element()
}

/// The guides, or what the words find, one row each.
fn list(app: AppState, listing: Listing<'_>, query: &str) -> AnyElement {
    let (caption, rows) = match listing {
        Listing::Guides(roots) => ("Guides", rows(app, "help-guide", &roots)),
        Listing::Found(found) => ("Found", rows(app, "help-result", &found)),
        Listing::Nothing => {
            return dim(
                app,
                format!(
                    "No guide section matches “{}”. Try fewer words or clear the search to browse.",
                    query.trim()
                ),
            )
            .test_id("help-empty")
            .into_element();
        }
    };
    view()
        .min_w(px(0.0))
        .child(h3(app, caption, None))
        .child(
            view()
                .min_w(px(0.0))
                .role(AccessibilityRole::List)
                .label(caption)
                .children(rows),
        )
        .into_element()
}

/// A row per section, `<prefix>-<n>`, each reading its section on a press: the title over its
/// first line, the title alone in a terminal, which keeps a row to a line.
fn rows(app: AppState, prefix: &str, sections: &[&Section]) -> Vec<AnyElement> {
    sections
        .iter()
        .enumerate()
        .map(|(at, section)| {
            let title = help::title(section);
            let id = section.id.clone();
            let press = move || app.open_guide(&id);
            let test_id = format!("{prefix}-{at}");
            if app.form == Form::Terminal {
                let content = vec![plain(app, title.clone()).truncate().into_element()];
                return list_row(app, title, test_id, || false, press, content);
            }
            let summary = help::summary(section);
            let words = view()
                .flex_1()
                .min_w(px(0.0))
                .gap(px(2.0))
                .child(plain(app, title.clone()).truncate())
                .children((!summary.is_empty()).then(|| dim(app, summary).truncate()))
                .into_element();
            list_row_tall(app, title, test_id, || false, press, vec![words])
        })
        .collect()
}

/// The section read: Back, its title and words, then its links to other sections and every
/// heading of its guide.
fn reader(app: AppState, reading: &Reading<'_>) -> AnyElement {
    let section = reading.section;
    let mut parts = vec![
        button_row(
            app,
            vec![button(
                app,
                "‹ Back",
                ButtonKind::Quiet,
                "btn-help-back",
                move || {
                    app.help_back();
                },
            )],
        ),
        space(app, 6.0),
        title(app, section),
        dim(app, section.id.clone())
            .test_id("help-section-id")
            .into_element(),
        space(app, 6.0),
        view()
            .test_id("help-body")
            .min_w(px(0.0))
            .child(crate::screens::markdown::guide_markdown(
                app,
                &section.markdown,
            ))
            .into_element(),
    ];
    if !reading.local.is_empty() {
        parts.push(h3(app, "Links in this section", None));
        parts.extend(reading.local.iter().map(|(at, link)| {
            // A local link's target is the section's exact id.
            let target = link.target.clone();
            let label = link.label.clone();
            list_row(
                app,
                label.clone(),
                format!("help-link-{at}"),
                || false,
                move || app.open_guide(&target),
                vec![plain(app, label).truncate().into_element()],
            )
        }));
    }
    if reading.headings.len() > 1 {
        parts.push(h3(app, "In this guide", None));
        parts.extend(reading.headings.iter().enumerate().map(|(at, heading)| {
            let current = heading.id == section.id;
            let id = heading.id.clone();
            let label = if at == 0 {
                "Introduction".to_owned()
            } else {
                heading.title.clone()
            };
            list_row(
                app,
                label.clone(),
                format!("help-heading-{at}"),
                move || current,
                move || app.open_guide(&id),
                vec![plain(app, label).truncate().into_element()],
            )
        }));
    }
    view()
        .test_id("help-reader")
        .min_w(px(0.0))
        .children(parts)
        .into_element()
}

/// The section's title: its guide's, then its own heading where it has one.
fn title(app: AppState, section: &Section) -> AnyElement {
    let words = text(help::title(section))
        .test_id("help-title")
        .role(AccessibilityRole::Header)
        .font_weight(FontWeight::BOLD)
        .text_color(color(Token::Ink));
    if app.form == Form::Terminal {
        return words.into_element();
    }
    words
        .text_size(px(if app.form == Form::Phone { 18.0 } else { 16.0 }))
        .into_element()
}
