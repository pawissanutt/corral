//! A project file opened over the page it was opened from: beside the page on desktop and in a
//! terminal (`file-preview`, closed by `btn-file-close` or Escape, the page staying as it was),
//! a pushed page on the phone whose Back returns to the source. The head names the file, the
//! project and exact version (`file-version`) and whether its bytes are live (`file-live`);
//! the requested lines are marked (`file-line-<n>`); what corrald could not show says why
//! (`file-unavailable`) with its one way on (`btn-file-offer`). Copy link (`btn-file-copy-link`)
//! copies the exact version's address; Open current version (`btn-file-current`) is the one
//! explicit step to the project's HEAD.

use nsh_core::prelude::*;

use crate::model::files::FileTarget;
use crate::model::files::mention::{Mention, Origin, SCHEME};
use crate::model::files::preview::{self, Body, Line, Offer, Preview};
use crate::model::hue::Hue;
use crate::model::{Destination, Form};
use crate::screens::files_code;
use crate::screens::markdown::{artifact_markdown, provide_styles};
use crate::state::AppState;
use crate::ui::icons::{Icon, icon};
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::kit::chip::chip;
use crate::ui::term;
use crate::ui::tokens::{FONT_MONO, FONT_TEXT, Token, color};

use super::PhonePage;

/// The side preview's width: a share of the window between bounds, points and Cells.
const SHARE: f32 = 0.42;
const MIN: f32 = 360.0;
const MAX: f32 = 620.0;
const CELLS: f32 = 64.0;
const MD_MAX: f32 = 820.0;

/// Desktop and terminal: the file open over the page, beside it; nothing while none is, or while
/// Desktop `Insight › Files` embeds the file review pane directly inside its split view.
/// `width` is the page's and the preview's together.
pub fn side(app: AppState, width: Signal<Option<f32>>) -> AnyElement {
    let target = computed(move || {
        let embedded_on_files = app.form == Form::Desktop
            && app
                .nav
                .with(|nav| nav.destination == Destination::Files && nav.live().is_none())
            && app.files.page.with(|state| state.project.is_some());
        if embedded_on_files {
            None
        } else {
            app.nav.with(|nav| nav.file().cloned())
        }
    });
    dynamic(move || {
        let target = target.get();
        untracked(|| match target {
            Some(target) => {
                let rule = match app.form {
                    Form::Terminal => term::vrule(),
                    _ => view()
                        .w(px(1.0))
                        .flex_none()
                        .bg(color(Token::Rule))
                        .into_element(),
                };
                let panel = view()
                    .test_id("file-preview")
                    .flex_none()
                    .min_h(px(0.0))
                    .flex_col()
                    .bg(color(Token::Bg));
                let panel = match app.form {
                    // Half a narrow grid at most, so the page beside it keeps room.
                    Form::Terminal => panel.w(move || {
                        let half = width.get().unwrap_or(0.0) * 0.5;
                        px(half.min(term::cells(CELLS).0))
                    }),
                    _ => panel.w(move || px((width.get().unwrap_or(0.0) * SHARE).clamp(MIN, MAX))),
                };
                view()
                    .flex_none()
                    .min_h(px(0.0))
                    .flex_row()
                    .child(rule)
                    .child(panel.child(shown(app, target, true, false)))
                    .into_element()
            }
            None => view().into_element(),
        })
    })
    .into_element()
}

/// Integrated right-hand review pane inside Desktop `Insight › Files`.
pub fn embedded(app: AppState, target: FileTarget) -> AnyElement {
    view()
        .test_id("file-preview")
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .bg(color(Token::Bg))
        .child(shown(app, target, true, true))
        .into_element()
}

/// The phone's pushed page: the file's name as its title, its Back naming the page under it.
pub fn phone(app: AppState, target: FileTarget) -> PhonePage {
    PhonePage {
        title: target.name().to_owned(),
        body: shown(app, target, false, false),
        trailing: None,
        bar: None,
        ask: false,
        scroll: true,
    }
}

/// A row per file a text links: its path and lines, the project and version it opens at
/// (`file-link-<address>`, the address as its link writes it).
pub fn links(app: AppState, files: Vec<FileTarget>) -> AnyElement {
    let rows: Vec<AnyElement> = files
        .into_iter()
        .map(|target| {
            let shown = format!("{}{}", target.path, target.line_suffix());
            let at = format!("{} · {}", target.project, target.version.label());
            crate::screens::task::parts::link_row(
                app,
                format!("file-link-{}", target.path()),
                format!("Open {shown} at {at}"),
                vec![crate::screens::task::parts::mono_words(app, shown)],
                at,
                "file".into(),
                move || app.open_file(target.clone()),
            )
        })
        .collect();
    let list = view().children(rows);
    match app.form {
        Form::Terminal => list.pl(term::cells(2.0)).into_element(),
        Form::Desktop | Form::Phone => list.pt(px(4.0)).into_element(),
    }
}

/// A row per file a plain text mentions (`file-mention-<path>`): its path and lines, and where
/// it opens: the version the text recorded, or that it recorded none. Nothing is read until one
/// is pressed.
pub fn mentions(app: AppState, origin: Origin, found: Vec<Mention>) -> AnyElement {
    let rows: Vec<AnyElement> = found
        .into_iter()
        .map(|mention| {
            let target = origin.target(&mention);
            let shown = format!("{}{}", mention.path, target.line_suffix());
            let at = match &origin.version {
                Some(version) => format!("{} · {}", origin.project, version.label()),
                None => format!("{} · version not recorded", origin.project),
            };
            crate::screens::task::parts::link_row(
                app,
                format!("file-mention-{}", mention.url().trim_start_matches(SCHEME)),
                format!("Open {shown} in {at}"),
                vec![crate::screens::task::parts::mono_words(app, shown)],
                at,
                "file".into(),
                move || app.open_file(target.clone()),
            )
        })
        .collect();
    let list = view().children(rows);
    match app.form {
        Form::Terminal => list.pl(term::cells(2.0)).into_element(),
        Form::Desktop | Form::Phone => list.pt(px(4.0)).into_element(),
    }
}

/// Where a visit's own read of moving bytes stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Visit {
    /// A read sent before this visit is still out: once it settles, ask again.
    Superseded,
    /// This visit asked; its read has not been seen going out yet.
    Asked,
    /// This visit's read went out: what settles now is its answer.
    Fresh,
}

/// Keeps the target's read loaded while it shows, and pins a resolved selection to its exact
/// version once corrald has answered. Bytes that can move (a live worktree, a selection) are
/// asked for again on every visit, and a selection pins only to this visit's answer, never to
/// a resolution cached from an earlier visit or answered to a read sent before it.
fn keep(app: AppState, target: &FileTarget) {
    use crate::model::DataState;
    // A version the text does not record is read only once the owner asks for one.
    if !preview::reads(target) {
        return;
    }
    let read = preview::read(target);
    let moving = target.version.mutable();
    let (cached, loading) = untracked(|| {
        app.feed.with(|feed| {
            feed.detail(&read)
                .map_or((false, false), |cache| (true, cache.loading))
        })
    });
    // The sample answers at once and its HEAD never moves.
    let visit = stored(
        if !moving || !cached || untracked(|| app.data.get()) == DataState::Fixture {
            Visit::Fresh
        } else if loading {
            Visit::Superseded
        } else {
            Visit::Asked
        },
    );
    // Pinned against cache eviction while it shows; read again if it was evicted anyway.
    app.watch_detail(read.clone(), true);
    let watched = read.clone();
    cleanup(move || app.watch_detail(watched.clone(), false));
    let absent = {
        let read = read.clone();
        computed(move || app.feed.with(|feed| feed.detail(&read).is_none()))
    };
    let asked = read.clone();
    effect(move || {
        let _evicted = absent.get();
        if app.data.get() == DataState::Disconnected {
            return;
        }
        untracked(|| {
            if moving {
                app.refresh(asked.clone());
            } else {
                app.load(asked.clone());
            }
        });
    });
    let settled = computed(move || {
        app.feed.with(|feed| {
            feed.detail(&read)
                .map(|cache| (cache.loading, cache.error.is_some()))
        })
    });
    let again = preview::read(target);
    let shown = target.clone();
    let resolved = computed(move || app.feed.with(|feed| preview::resolved(feed, &shown)));
    let opened = target.clone();
    effect(move || {
        let settled = settled.get();
        let loading = matches!(settled, Some((true, _)));
        match visit.get() {
            Visit::Superseded if !loading => {
                visit.replace(Visit::Asked);
                untracked(|| app.refresh(again.clone()));
            }
            Visit::Asked if loading => {
                visit.replace(Visit::Fresh);
            }
            Visit::Fresh if settled == Some((false, false)) => {
                if let Some(version) = resolved.get() {
                    untracked(|| app.pin_file(&opened, version));
                }
            }
            _ => {}
        }
    });
}

/// The file's preview, or its folder in the preview's place after Show in folder (the page
/// under it staying as it was).
fn shown(app: AppState, target: FileTarget, beside: bool, embedded: bool) -> AnyElement {
    let opened = target.clone();
    let folder = computed(move || {
        app.files
            .folder
            .with(|folder| folder.as_ref().is_some_and(|(file, _)| *file == opened))
    });
    dynamic(move || {
        if folder.get() {
            untracked(|| super::files_browse::folder(app, beside))
        } else {
            let target = target.clone();
            untracked(|| body(app, target, beside, embedded))
        }
    })
    .into_element()
}

fn body(app: AppState, target: FileTarget, beside: bool, embedded: bool) -> AnyElement {
    keep(app, &target);
    let rendered_md = signal(
        app.form != Form::Terminal
            && files_code::is_markdown(target.name())
            && target.lines.is_none(),
    );
    let shown = target.clone();
    let preview = computed(move || app.feed.with(|feed| preview::preview(feed, &shown)));
    let form = app.form;
    let content = dynamic(move || {
        let preview = preview.get();
        untracked(|| drawn(app, &preview, beside, embedded, rendered_md))
    });
    let column = view().flex_1().min_h(px(0.0)).min_w(px(0.0)).flex_col();
    match form {
        // The phone's shell scrolls the page.
        Form::Phone => column
            .px(px(16.0))
            .py(px(8.0))
            .child(content)
            .into_element(),
        Form::Desktop if embedded => content,
        Form::Desktop => column
            .child(scroll().flex_1().child(view().p(px(14.0)).child(content)))
            .into_element(),
        Form::Terminal => column
            .child(
                scroll()
                    .flex_1()
                    .child(view().px(term::cells(1.0)).child(content)),
            )
            .into_element(),
    }
}

fn drawn(
    app: AppState,
    preview: &Preview,
    beside: bool,
    embedded: bool,
    rendered_md: Signal<bool>,
) -> AnyElement {
    let form = app.form;
    let gap = if form == Form::Terminal { 0.0 } else { 10.0 };
    let is_md = form != Form::Terminal
        && matches!(preview.body, Body::Lines { .. })
        && files_code::is_markdown(&preview.name);
    let lang = (form != Form::Terminal)
        .then(|| files_code::language_label(&preview.name))
        .flatten();

    if form == Form::Desktop {
        let line_count = match &preview.body {
            Body::Lines { lines, .. } => Some(lines.len()),
            _ => None,
        };
        let header = view()
            .flex_none()
            .flex_col()
            .gap(px(8.0))
            .bg(color(Token::Surface))
            .border_b_1()
            .border_color(color(Token::Rule))
            .px(px(if embedded { 20.0 } else { 14.0 }))
            .py(px(if embedded { 12.0 } else { 10.0 }))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(view().flex_none().child(icon(
                        Icon::Files,
                        15.0,
                        color(files_code::icon_token(&preview.name)),
                    )))
                    .child(view().flex_1().min_w(px(0.0)).child(path(app, preview)))
                    .children(lang.map(|label| chip(app, label.to_owned(), Hue::Corral)))
                    .children(line_count.map(|n| chip(app, format!("{n} lines"), Hue::Neutral)))
                    .children(is_md.then(|| files_code::markdown_mode_toggle(rendered_md)))
                    .children(beside.then(|| close_button(app))),
            )
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(version_pills(app, preview))
                    .child(action_buttons(app, preview)),
            )
            .child(note(app, &preview.version_hint))
            .children(
                preview
                    .link
                    .as_ref()
                    .filter(|link| link.live)
                    .map(|_| note(app, "A live link shows the worktree as it is when opened.")),
            );

        let body_area = match &preview.body {
            Body::Reading => note(app, "Reading…"),
            Body::Lines { lines, note: words } => view()
                .flex_col()
                .gap(px(gap))
                .child(markdown_or_source(
                    app,
                    &preview.name,
                    lines,
                    is_md,
                    rendered_md,
                ))
                .children(words.as_deref().map(|words| note(app, words)))
                .into_element(),
            Body::Unavailable { words, offer } => unavailable(app, words, offer.clone()),
            Body::Unrecorded { words, current } => unrecorded(app, words, current.clone()),
            Body::Choose { words, choices } => choose(app, words, choices),
        };

        if embedded {
            return view()
                .flex_1()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .flex_col()
                .child(header)
                .child(
                    scroll()
                        .flex_1()
                        .min_h(px(0.0))
                        .child(view().px(px(20.0)).py(px(16.0)).child(body_area)),
                )
                .into_element();
        }
        return view()
            .flex_col()
            .gap(px(gap))
            .child(header.rounded(px(8.0)).border_1())
            .child(body_area)
            .into_element();
    }

    view()
        .flex_col()
        .gap(px(gap))
        .children(beside.then(|| head(app)))
        .child(path(app, preview))
        .child(version(app, preview))
        .children(is_md.then(|| files_code::markdown_mode_toggle(rendered_md)))
        .child(match &preview.body {
            Body::Reading => note(app, "Reading…"),
            Body::Lines { lines, note: words } => view()
                .flex_col()
                .gap(px(gap))
                .child(markdown_or_source(
                    app,
                    &preview.name,
                    lines,
                    is_md,
                    rendered_md,
                ))
                .children(words.as_deref().map(|words| note(app, words)))
                .into_element(),
            Body::Unavailable { words, offer } => unavailable(app, words, offer.clone()),
            Body::Unrecorded { words, current } => unrecorded(app, words, current.clone()),
            Body::Choose { words, choices } => choose(app, words, choices),
        })
        .child(actions(app, preview))
        .into_element()
}

fn markdown_or_source(
    app: AppState,
    name: &str,
    lines: &[Line],
    is_md: bool,
    rendered_md: Signal<bool>,
) -> AnyElement {
    let name = name.to_owned();
    let lines = lines.to_vec();
    if !is_md {
        return files_code::source(app, &name, &lines);
    }
    let md_raw: String = lines
        .iter()
        .map(|l| files_code::display_line(&l.text))
        .collect::<Vec<_>>()
        .join("\n");
    let card_pad = if app.form == Form::Phone { 14.0 } else { 20.0 };
    dynamic(move || {
        if rendered_md.get() {
            untracked(|| {
                provide_styles(app);
                view()
                    .test_id("file-markdown")
                    .max_w(px(MD_MAX))
                    .p(px(card_pad))
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(color(Token::Rule))
                    .bg(color(Token::Surface))
                    .child(artifact_markdown(app, &md_raw))
                    .into_element()
            })
        } else {
            untracked(|| files_code::source(app, &name, &lines))
        }
    })
    .into_element()
}

fn close_button(app: AppState) -> AnyElement {
    button(
        app,
        if app.form == Form::Terminal {
            "×"
        } else {
            "Close"
        },
        ButtonKind::Quiet,
        "btn-file-close",
        move || {
            app.close_file();
        },
    )
}

/// The side preview's title and Close.
fn head(app: AppState) -> AnyElement {
    let title = text("File preview")
        .font_weight(FontWeight::BOLD)
        .text_color(color(Token::Ink));
    let title = match app.form {
        Form::Terminal => title,
        _ => title.font_family(FONT_TEXT).text_size(px(15.0)),
    };
    view()
        .flex_row()
        .items_center()
        .child(view().flex_1().child(title))
        .child(close_button(app))
        .into_element()
}

/// The folder in quiet words, the file's name and the requested lines.
fn path(app: AppState, preview: &Preview) -> AnyElement {
    let folder = (!preview.folder.is_empty()).then(|| {
        text(format!("{} / ", preview.folder))
            .text_color(color(Token::Ink3))
            .into_element()
    });
    let name = text(format!("{}{}", preview.name, preview.lines))
        .font_weight(FontWeight::BOLD)
        .text_color(color(Token::Ink));
    let row = view()
        .test_id("file-path")
        .flex_row()
        .flex_wrap()
        .items_center()
        .children(folder)
        .child(name);
    match app.form {
        Form::Terminal => row.into_element(),
        _ => row
            .font_family(FONT_MONO)
            .text_size(px(13.0))
            .into_element(),
    }
}

fn version_pills(app: AppState, preview: &Preview) -> AnyElement {
    let pinned = chip(
        app,
        format!("{} · {}", preview.project, preview.version),
        if preview.live { Hue::Held } else { Hue::Corral },
    );
    let kind = if preview.live {
        view()
            .test_id("file-live")
            .child(chip(app, "Live", Hue::Held))
            .into_element()
    } else {
        chip(app, "Read only", Hue::Neutral)
    };
    view()
        .test_id("file-version")
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(if app.form == Form::Terminal { 8.0 } else { 6.0 }))
        .child(pinned)
        .child(kind)
        .into_element()
}

/// Project and version, and whether the bytes shown are live or fixed.
fn version(app: AppState, preview: &Preview) -> AnyElement {
    view()
        .flex_col()
        .gap(px(4.0))
        .child(version_pills(app, preview))
        .child(note(app, &preview.version_hint))
        .into_element()
}

fn unavailable(app: AppState, words: &str, offer: Option<Offer>) -> AnyElement {
    let offered = offer.map(|offer| {
        let label = offer.label();
        button(
            app,
            label,
            ButtonKind::Ghost,
            "btn-file-offer",
            move || match offer.clone() {
                Offer::Current(target) | Offer::FromStart(target) | Offer::Find(target) => {
                    app.open_file(target)
                }
                Offer::Retry(read) => app.refresh(read),
            },
        )
    });
    view()
        .test_id("file-unavailable")
        .flex_col()
        .items_start()
        .gap(px(8.0))
        .child(
            text(words.to_owned())
                .text_color(color(Token::Ink))
                .into_element(),
        )
        .children(offered)
        .into_element()
}

/// A mention whose text records no version: why nothing is shown yet, and the explicit step
/// to the current version (`btn-file-unrecorded`).
fn unrecorded(app: AppState, words: &str, current: FileTarget) -> AnyElement {
    view()
        .test_id("file-unrecorded")
        .flex_col()
        .items_start()
        .gap(px(8.0))
        .child(
            text(words.to_owned())
                .text_color(color(Token::Ink))
                .into_element(),
        )
        .child(button(
            app,
            "Open current version",
            ButtonKind::Ghost,
            "btn-file-unrecorded",
            move || app.open_file(current.clone()),
        ))
        .into_element()
}

/// The files of a mentioned name, one row each (`file-choice-<n>`), for the owner to choose:
/// the file opens in the chooser's place, so Back still returns to the text.
fn choose(app: AppState, words: &str, choices: &[FileTarget]) -> AnyElement {
    let rows: Vec<AnyElement> = choices
        .iter()
        .enumerate()
        .map(|(n, choice)| {
            let choice = choice.clone();
            let shown = format!("{}{}", choice.path, choice.line_suffix());
            crate::screens::task::parts::link_row(
                app,
                format!("file-choice-{n}"),
                format!("Open {shown}"),
                vec![crate::screens::task::parts::mono_words(app, shown)],
                choice.version.label(),
                "file".into(),
                move || app.open_file(choice.clone()),
            )
        })
        .collect();
    view()
        .test_id("file-choose")
        .flex_col()
        .gap(px(6.0))
        .child(
            text(words.to_owned())
                .text_color(color(Token::Ink))
                .into_element(),
        )
        .child(view().flex_col().children(rows))
        .into_element()
}

fn action_buttons(app: AppState, preview: &Preview) -> AnyElement {
    let copy = preview.link.clone().map(|link| {
        let label = if link.live {
            "Copy live link"
        } else {
            "Copy link"
        };
        button(
            app,
            label,
            ButtonKind::Ghost,
            "btn-file-copy-link",
            move || app.copy_file_link(&link.path),
        )
    });
    let reread = preview.reread.clone().map(|read| {
        button(
            app,
            "Reread",
            ButtonKind::Quiet,
            "btn-file-reread",
            move || app.refresh(read.clone()),
        )
    });
    let current = preview.current.clone().map(|target| {
        button(
            app,
            "Open current version",
            ButtonKind::Quiet,
            "btn-file-current",
            move || app.open_file(target.clone()),
        )
    });
    // Only at an exact version: the folder must show the very revision the preview read.
    let folder = preview.target.version.source().map(|_| {
        let target = preview.target.clone();
        button(
            app,
            "Show in folder",
            ButtonKind::Quiet,
            "btn-file-show-folder",
            move || app.show_in_folder(&target),
        )
    });
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .children(copy)
        .children(reread)
        .children(folder)
        .children(current)
        .into_element()
}

/// Copy link, Reread for a live worktree, and the explicit step to the current version.
fn actions(app: AppState, preview: &Preview) -> AnyElement {
    let live_note = preview
        .link
        .as_ref()
        .filter(|link| link.live)
        .map(|_| note(app, "A live link shows the worktree as it is when opened."));
    view()
        .flex_col()
        .gap(px(6.0))
        .child(action_buttons(app, preview))
        .children(live_note)
        .into_element()
}

fn note(app: AppState, words: &str) -> AnyElement {
    let words = text(words.to_owned()).text_color(color(Token::Ink3));
    match app.form {
        Form::Terminal => words.into_element(),
        _ => words
            .font_family(FONT_TEXT)
            .text_size(px(12.5))
            .into_element(),
    }
}
