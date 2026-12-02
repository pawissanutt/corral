//! The open document and the open folder. A document shows its title, type and description,
//! its source (the exact artifact reference its shown revision names, which opens that artifact
//! as Artifacts shows it), its facts, revisions (newest first; one press shows it), its related
//! tasks, evidence and lenses as links, then the shown revision's content, drawn as the
//! Artifacts preview draws it.
//!
//! Test ids: "documents-doc-title", "documents-source", "btn-documents-source",
//! "doc-rev-<n>", "btn-documents-task-<T>", "btn-documents-evidence-<ref>",
//! "btn-documents-lens-<id>", "documents-content", "documents-folder-title".

use nsh_core::prelude::*;

use super::quiet;
use super::tree::doc_hue;
use crate::model::artifacts::content::{Body, Content};
use crate::model::documents::open::Go;
use crate::model::documents::{
    Action, CONTENT, DocView, EVIDENCE, Item, LENSES, LOADING_DOCUMENT, OPEN_SOURCE, Page, RELATED,
    REVISIONS, RevisionRow, Row, SOURCE, STALE, Status, TASKS, unavailable,
};
use crate::model::files::mention::Origin;
use crate::model::text::span;
use crate::model::{Destination, Form, Hue};
use crate::screens::markdown::{artifact_markdown, provide_styles};
use crate::screens::mentions::with_origin;
use crate::state::AppState;
use crate::ui::icons::{Icon, icon};
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::kit::chip::chip;
use crate::ui::kit::marks::{hue_ink, preview_line};
use crate::ui::kit::notice::{loading, notice};
use crate::ui::kit::rows::list_row_tall;
use crate::ui::kit::text::{dim, h3, label_value, mono, plain};
use crate::ui::term;
use crate::ui::tokens::{FONT_MONO, FONT_TEXT, Token, color};

/// A wide image stops at this width, as the Artifacts preview's does.
const IMAGE_MAX: f32 = 640.0;
/// Optimal reading column width for document prose.
const DOC_MEASURE: f32 = 820.0;

fn gap(app: AppState) -> f32 {
    if app.form == Form::Terminal {
        0.0
    } else {
        12.0
    }
}

fn title(app: AppState, words: String, id: &str) -> AnyElement {
    text(words)
        .test_id(id)
        .font_weight(FontWeight::BOLD)
        .text_color(color(Token::Ink))
        .when(app.form != Form::Terminal, |t| {
            t.font_family(FONT_TEXT)
                .text_size(px(20.0))
                .line_height(px(26.0))
        })
        .into_element()
}

/// Overview shown when no folder or document is selected yet.
pub(super) fn library_hint(app: AppState, data: Memo<Page>, fallback: &'static str) -> AnyElement {
    if app.form == Form::Terminal {
        return quiet(app, fallback).into_element();
    }
    let summary = computed(move || {
        data.with(|page| (page.folder_count, page.doc_count, page.project.clone()))
    });
    dynamic(move || {
        let (folders, docs, project) = summary.get();
        let subtitle = match project {
            Some(project) => format!(
                "{project} holds {folders} {} and {docs} {}.",
                if folders == 1 { "folder" } else { "folders" },
                if docs == 1 { "document" } else { "documents" }
            ),
            None => String::new(),
        };
        Some(untracked(|| {
            view()
                .max_w(px(560.0))
                .p(px(24.0))
                .gap(px(10.0))
                .rounded(px(10.0))
                .border_1()
                .border_color(color(Token::Rule))
                .bg(color(Token::Surface))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .child(icon(Icon::Documents, 20.0, color(Token::AccentInk)))
                        .child(
                            text("Documents library")
                                .font_family(FONT_TEXT)
                                .text_size(px(16.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(color(Token::Ink)),
                        ),
                )
                .children((!subtitle.is_empty()).then(|| plain(app, subtitle).into_element()))
                .child(quiet(app, fallback))
                .into_element()
        }))
    })
    .into_element()
}

/// The open folder: its name, counts, and a clickable directory index of direct items.
pub(super) fn folder(app: AppState, data: Memo<Page>) -> AnyElement {
    let shown = computed(move || data.with(|page| page.folder.clone()));
    dynamic(move || {
        let folder = shown.get()?;
        Some(untracked(|| {
            let form = app.form;
            let header = view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .when(form != Form::Terminal, |v| {
                    v.child(icon(Icon::Project, 18.0, color(Token::AccentInk)))
                })
                .child(title(app, folder.name.clone(), "documents-folder-title"))
                .child(chip(app, folder.id.clone(), Hue::Neutral))
                .child(quiet(app, folder.words.clone()));

            let index = if form == Form::Terminal || folder.children.is_empty() {
                None
            } else {
                Some(
                    view()
                        .rounded(px(10.0))
                        .border_1()
                        .border_color(color(Token::Rule))
                        .bg(color(Token::Surface))
                        .overflow_hidden()
                        .children(
                            folder
                                .children
                                .into_iter()
                                .enumerate()
                                .map(|(idx, child)| folder_child_row(app, child, idx > 0)),
                        )
                        .into_element(),
                )
            };

            view()
                .max_w(px(DOC_MEASURE))
                .gap(px(gap(app)))
                .child(header)
                .children(index)
                .into_element()
        }))
    })
    .into_element()
}

fn folder_child_row(app: AppState, row: Row, border_top: bool) -> AnyElement {
    let open = row.item.clone();
    let is_folder = matches!(row.item, Item::Folder(_));
    let glyph = if is_folder {
        icon(Icon::Project, 14.0, color(Token::Ink2))
    } else {
        icon(Icon::Files, 14.0, hue_ink(doc_hue(&row.kind)))
    };
    let tail = if is_folder { row.words } else { row.kind };
    view()
        .accessible(true)
        .role(AccessibilityRole::Button)
        .label(row.label)
        .cursor_pointer()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .px(px(14.0))
        .py(px(10.0))
        .when(border_top, |v| {
            v.border_t_1().border_color(color(Token::Rule))
        })
        .hover(|s| s.bg(color(Token::Surface2)))
        .on_press(move || app.documents_act(Action::Open(Some(open.clone()))))
        .child(view().flex_none().child(glyph))
        .child(
            plain(app, row.title)
                .font_weight(FontWeight::SEMIBOLD)
                .number_of_lines(1u32)
                .flex_1()
                .min_w(px(0.0)),
        )
        .child(quiet(app, tail).flex_shrink_0())
        .into_element()
}

/// The open document, rebuilt only when what it shows changes.
pub(super) fn document(app: AppState, data: Memo<Page>) -> AnyElement {
    let shown = computed(move || data.with(|page| page.document.clone()));
    // A document records no source revision: its file mentions say so when opened.
    let origin = computed(move || {
        data.with(|page| {
            page.project
                .as_deref()
                .map(|project| Origin::new(project, None))
        })
    });
    with_origin(origin, move || {
        dynamic(move || {
            let document = shown.get()?;
            Some(untracked(|| document_view(app, document)))
        })
        .into_element()
    })
}

fn document_view(app: AppState, doc: DocView) -> AnyElement {
    let form = app.form;
    let mut parts = vec![title(app, doc.title.clone(), "documents-doc-title")];
    let mut tags: Vec<AnyElement> = Vec::new();
    if !doc.doc_type.is_empty() {
        tags.push(chip(app, doc.doc_type.clone(), doc_hue(&doc.doc_type)));
    }
    if doc.older {
        tags.push(chip(
            app,
            format!("Revision {} of {}", doc.revision, doc.current),
            Hue::Held,
        ));
    } else if doc.current > 0 {
        tags.push(chip(
            app,
            format!("Rev {} · Current", doc.revision),
            Hue::Ok,
        ));
    }
    if !tags.is_empty() {
        parts.push(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .children(tags)
                .into_element(),
        );
    }
    if let Some(description) = doc.description.clone().filter(|d| !d.is_empty()) {
        parts.push(
            plain(app, description)
                .when(form != Form::Terminal, |t| {
                    t.text_size(px(13.5))
                        .line_height(px(20.0))
                        .text_color(color(Token::Ink2))
                })
                .into_element(),
        );
    }
    match &doc.status {
        Status::Loading => parts.push(loading(app, LOADING_DOCUMENT, &[(0.6, 1.0), (0.4, 1.0)])),
        Status::Unavailable(why) => {
            parts.push(notice(app, Hue::Fail, &vec![span(unavailable(why))], None))
        }
        Status::Stale(why) => parts.push(notice(
            app,
            Hue::Held,
            &vec![span(format!("{STALE} {why}"))],
            None,
        )),
        Status::Ready => {}
    }

    let mut meta_items = vec![source(app, &doc.artifact, doc.revision)];
    meta_items.extend(
        doc.facts.iter().map(|(label, value)| {
            label_value(app, *label, plain(app, value.clone()).into_element())
        }),
    );
    meta_items.push(label_value(
        app,
        "Link",
        mono(app, doc.link.clone()).into_element(),
    ));
    if form == Form::Terminal {
        parts.extend(meta_items);
    } else {
        parts.push(
            view()
                .px(px(14.0))
                .py(px(10.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(color(Token::Rule))
                .bg(color(Token::Surface2))
                .flex_row()
                .flex_wrap()
                .gap(px(14.0))
                .children(meta_items)
                .into_element(),
        );
    }

    let content_node = view()
        .test_id("documents-content")
        .min_w(px(0.0))
        .when(form != Form::Terminal, |v| {
            v.p(px(if form == Form::Desktop { 20.0 } else { 14.0 }))
                .rounded(px(10.0))
                .border_1()
                .border_color(color(Token::Rule))
                .bg(color(Token::Surface))
        })
        .child(content(app, &doc.content))
        .into_element();
    parts.push(h3(app, CONTENT, Some(format!("revision {}", doc.revision))));
    parts.push(content_node);

    if !doc.revisions.is_empty() {
        parts.push(h3(app, REVISIONS, Some(doc.revisions.len().to_string())));
        let current = doc.current;
        if form == Form::Terminal {
            parts.extend(
                doc.revisions
                    .into_iter()
                    .map(|row| revision(app, row, current)),
            );
        } else {
            parts.push(
                view()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(color(Token::Rule))
                    .bg(color(Token::Surface))
                    .overflow_hidden()
                    .children(
                        doc.revisions
                            .into_iter()
                            .map(|row| revision(app, row, current)),
                    )
                    .into_element(),
            );
        }
    }
    if let Some(related) = related(app, doc.revision, &doc.tasks, &doc.evidence, &doc.lenses) {
        parts.push(h3(app, RELATED, None));
        parts.push(related);
    }

    view()
        .test_id("documents-document")
        .max_w(px(DOC_MEASURE))
        .gap(px(gap(app)))
        .min_w(px(0.0))
        .children(parts)
        .into_element()
}

/// The exact artifact reference the shown revision names, which opens it in Artifacts.
fn source(app: AppState, artifact: &str, revision: u32) -> AnyElement {
    if artifact.is_empty() {
        return label_value(app, SOURCE, dim(app, "—").into_element());
    }
    let reference = artifact.to_owned();
    let line = view()
        .test_id("documents-source")
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .child(mono(app, artifact.to_owned()))
        .child(button(
            app,
            OPEN_SOURCE,
            ButtonKind::Ghost,
            "btn-documents-source",
            move || check(app, revision, Go::Artifact(reference.clone())),
        ))
        .into_element();
    label_value(app, SOURCE, line)
}

fn revision(app: AppState, row: RevisionRow, current: u32) -> AnyElement {
    let shown = row.shown;
    let number = row.number;
    // The current revision is shown by naming none, so a newer one replaces it when it lands.
    let press = move || app.documents_act(Action::Revision((number != current).then_some(number)));
    let mut first = vec![
        plain(app, row.words.clone())
            .number_of_lines(1u32)
            .flex_1()
            .min_w(px(0.0))
            .into_element(),
    ];
    if row.current {
        first.push(chip(app, "current", Hue::Ok));
    }
    let lines = view()
        .flex_1()
        .min_w(px(0.0))
        .gap(px(2.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .children(first),
        )
        .children(row.note.clone().map(|note| quiet(app, note).into_element()))
        .into_element();
    let label = format!("{}{}", row.words, if shown { ", shown" } else { "" });
    list_row_tall(app, label, row.id, move || shown, press, vec![lines])
}

/// A press opens nothing yet: corrald first checks that the reference still belongs to the
/// document's project (`documents::open`).
fn check(app: AppState, revision: u32, go: Go) {
    app.documents_act(Action::Check { revision, go });
}

/// Links, never copies: a task opens its page, evidence its artifact, a lens Insight › Lenses.
fn related(
    app: AppState,
    revision: u32,
    tasks: &[String],
    evidence: &[String],
    lenses: &[String],
) -> Option<AnyElement> {
    if tasks.is_empty() && evidence.is_empty() && lenses.is_empty() {
        return None;
    }
    let group = |caption: &'static str, buttons: Vec<AnyElement>| {
        (!buttons.is_empty()).then(|| {
            label_value(
                app,
                caption,
                view()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(6.0))
                    .children(buttons)
                    .into_element(),
            )
        })
    };
    let tasks = tasks
        .iter()
        .map(|task| {
            let open = task.clone();
            button(
                app,
                task.clone(),
                ButtonKind::Ghost,
                format!("btn-documents-task-{task}"),
                move || check(app, revision, Go::Task(open.clone())),
            )
        })
        .collect();
    let evidence = evidence
        .iter()
        .map(|reference| {
            let open = reference.clone();
            button(
                app,
                reference.clone(),
                ButtonKind::Ghost,
                format!("btn-documents-evidence-{reference}"),
                move || check(app, revision, Go::Artifact(open.clone())),
            )
        })
        .collect();
    let lenses = lenses
        .iter()
        .map(|lens| {
            let open = lens.clone();
            button(
                app,
                lens.clone(),
                ButtonKind::Ghost,
                format!("btn-documents-lens-{lens}"),
                move || {
                    app.go(Destination::Lenses);
                    app.system_act(crate::model::system::Action::Lens(open.clone()));
                },
            )
        })
        .collect();
    Some(
        view()
            .gap(px(gap(app)))
            .children(group(TASKS, tasks))
            .children(group(EVIDENCE, evidence))
            .children(group(LENSES, lenses))
            .into_element(),
    )
}

/// The content as its kind is drawn, then what is left out of it: the Artifacts preview's
/// drawing, markdown through the same renderer.
fn content(app: AppState, content: &Content) -> AnyElement {
    let drawn = match &content.body {
        Body::Loading => dim(app, LOADING_DOCUMENT).into_element(),
        Body::Failed(why) => dim(app, why.clone())
            .text_color(hue_ink(Hue::Fail))
            .into_element(),
        Body::Facts(why) => dim(app, *why).into_element(),
        Body::Markdown(words) => {
            provide_styles(app);
            view()
                .min_w(px(0.0))
                .child(artifact_markdown(app, words))
                .into_element()
        }
        Body::Diff(lines) => code(app, lines.iter().map(|l| (l.text.as_str(), l.hue)), true),
        Body::Log(lines) => code(app, lines.iter().map(|l| (l.text.as_str(), l.hue)), false),
        Body::Text(words) => code(app, words.lines().map(|line| (line, Hue::Neutral)), false),
        Body::Image(uri) => view()
            .max_w(px(IMAGE_MAX))
            .rounded(px(6.0))
            .border_1()
            .border_color(color(Token::Rule))
            .overflow_hidden()
            .child(image(uri.clone()).w_full())
            .into_element(),
    };
    view()
        .gap(px(if app.form == Form::Terminal { 0.0 } else { 6.0 }))
        .child(drawn)
        .children(content.cut.clone().map(|cut| dim(app, cut).into_element()))
        .into_element()
}

/// Lines in mono, each in its colour, scrolling sideways rather than wrapping.
fn code<'a>(app: AppState, lines: impl Iterator<Item = (&'a str, Hue)>, diff: bool) -> AnyElement {
    let mut spans = Vec::new();
    for (at, (line, hue)) in lines.enumerate() {
        if at > 0 {
            spans.push(text("\n"));
        }
        spans.push(preview_line(line.to_owned(), hue, diff));
    }
    let words = text("").text_color(color(Token::Ink)).children(spans);
    if app.form == Form::Terminal {
        return view().child(words).child(term::blank()).into_element();
    }
    view()
        .rounded(px(6.0))
        .border_1()
        .border_color(color(Token::Rule))
        .bg(color(Token::BgSunk))
        .overflow_hidden()
        .child(
            scroll().horizontal().child(
                view().flex_shrink_0().px(px(12.0)).py(px(10.0)).child(
                    words
                        .flex_shrink_0()
                        .font_family(FONT_MONO)
                        .text_size(px(12.0)),
                ),
            ),
        )
        .into_element()
}
