//! A project file opened over the page it was opened from: beside the page on desktop and in a
//! terminal (`file-preview`, closed by `btn-file-close` or Escape, the page staying as it was),
//! a pushed page on the phone whose Back returns to the source. The head names the file, the
//! project and exact version (`file-version`) and whether its bytes are live (`file-live`);
//! the requested lines are marked (`file-line-<n>`); what corrald could not show says why
//! (`file-unavailable`) with its one way on (`btn-file-offer`). Copy link (`btn-file-copy-link`)
//! copies the exact version's address; Open current version (`btn-file-current`) is the one
//! explicit step to the project's HEAD.

use nsh_core::prelude::*;

use crate::model::Form;
use crate::model::files::FileTarget;
use crate::model::files::mention::{Mention, Origin, SCHEME};
use crate::model::files::preview::{self, Body, Line, Offer, Preview};
use crate::model::hue::Hue;
use crate::state::AppState;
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

/// Desktop and terminal: the file open over the page, beside it; nothing while none is.
/// `width` is the page's and the preview's together.
pub fn side(app: AppState, width: Signal<Option<f32>>) -> AnyElement {
    let target = computed(move || app.nav.with(|nav| nav.file().cloned()));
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
                    .child(panel.child(shown(app, target, true)))
                    .into_element()
            }
            None => view().into_element(),
        })
    })
    .into_element()
}

/// The phone's pushed page: the file's name as its title, its Back naming the page under it.
pub fn phone(app: AppState, target: FileTarget) -> PhonePage {
    PhonePage {
        title: target.name().to_owned(),
        body: shown(app, target, false),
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
fn shown(app: AppState, target: FileTarget, beside: bool) -> AnyElement {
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
            untracked(|| body(app, target, beside))
        }
    })
    .into_element()
}

fn body(app: AppState, target: FileTarget, beside: bool) -> AnyElement {
    keep(app, &target);
    let shown = target.clone();
    let preview = computed(move || app.feed.with(|feed| preview::preview(feed, &shown)));
    let form = app.form;
    let content = dynamic(move || {
        let preview = preview.get();
        untracked(|| drawn(app, &preview, beside))
    });
    let column = view().flex_1().min_h(px(0.0)).min_w(px(0.0)).flex_col();
    match form {
        // The phone's shell scrolls the page.
        Form::Phone => column
            .px(px(16.0))
            .py(px(8.0))
            .child(content)
            .into_element(),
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

fn drawn(app: AppState, preview: &Preview, beside: bool) -> AnyElement {
    let form = app.form;
    let gap = if form == Form::Terminal { 0.0 } else { 10.0 };
    view()
        .flex_col()
        .gap(px(gap))
        .children(beside.then(|| head(app)))
        .child(path(app, preview))
        .child(version(app, preview))
        .child(match &preview.body {
            Body::Reading => note(app, "Reading…"),
            Body::Lines { lines, note: words } => view()
                .flex_col()
                .gap(px(gap))
                .child(source(app, lines))
                .children(words.as_deref().map(|words| note(app, words)))
                .into_element(),
            Body::Unavailable { words, offer } => unavailable(app, words, offer.clone()),
            Body::Unrecorded { words, current } => unrecorded(app, words, current.clone()),
            Body::Choose { words, choices } => choose(app, words, choices),
        })
        .child(actions(app, preview))
        .into_element()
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
        .child(button(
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
        ))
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

/// Project and version, and whether the bytes shown are live or fixed.
fn version(app: AppState, preview: &Preview) -> AnyElement {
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
        .flex_col()
        .gap(px(4.0))
        .child(
            view()
                .test_id("file-version")
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(if app.form == Form::Terminal { 8.0 } else { 6.0 }))
                .child(pinned)
                .child(kind),
        )
        .child(note(app, &preview.version_hint))
        .into_element()
}

/// The lines with their numbers, the requested ones marked.
fn source(app: AppState, lines: &[Line]) -> AnyElement {
    let form = app.form;
    let digits = lines.last().map_or(1, |line| line.number.to_string().len());
    let rows: Vec<AnyElement> = lines
        .iter()
        .map(|line| {
            let number = text(format!("{:>digits$}", line.number))
                .font_family(FONT_MONO)
                .text_color(color(if line.marked { Token::Ink } else { Token::Ink4 }));
            let words = text(display(&line.text))
                .font_family(FONT_MONO)
                .text_color(color(Token::Ink))
                .flex_shrink_0();
            let row = view()
                .test_id(&format!("file-line-{}", line.number))
                .flex_row()
                .gap(match form {
                    Form::Terminal => term::cells(1.0),
                    _ => px(12.0),
                })
                .child(number.flex_none())
                .child(words);
            let row = if line.marked {
                row.bg(color(Token::Sel))
            } else {
                row
            };
            match form {
                Form::Terminal => row.into_element(),
                Form::Desktop => row
                    .px(px(8.0))
                    .py(px(1.0))
                    .text_size(px(12.5))
                    .into_element(),
                Form::Phone => row
                    .px(px(8.0))
                    .py(px(2.0))
                    .text_size(px(13.0))
                    .into_element(),
            }
        })
        .collect();
    let block = view()
        .test_id("file-source")
        .selectable(true)
        .flex_col()
        .flex_shrink_0()
        .children(rows);
    match form {
        Form::Terminal => crate::ui::composer::terminal_selectable(app, view().selectable(true))
            .child(block)
            .into_element(),
        _ => view()
            .border_1()
            .border_color(color(Token::Rule2))
            .rounded(px(8.0))
            .py(px(6.0))
            .child(scroll().horizontal().child(block))
            .into_element(),
    }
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

/// Copy link, Reread for a live worktree, the session's own Files for a run's worktree, and the
/// explicit step to the current version.
fn actions(app: AppState, preview: &Preview) -> AnyElement {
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
    let classic = preview.classic.clone().map(|session| {
        let path = preview.target.path.clone();
        button(
            app,
            "Open in session Files",
            ButtonKind::Quiet,
            "btn-file-session-files",
            move || app.open_session_files(session.clone(), Some(path.clone())),
        )
    });
    let live_note = preview
        .link
        .as_ref()
        .filter(|link| link.live)
        .map(|_| note(app, "A live link shows the worktree as it is when opened."));
    view()
        .flex_col()
        .gap(px(6.0))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .children(copy)
                .children(reread)
                .children(folder)
                .children(classic)
                .children(current),
        )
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

/// Control characters other than tabs never reach the screen.
fn display(line: &str) -> String {
    line.chars()
        .map(|c| match c {
            '\t' => "    ".to_owned(),
            c if c.is_control() => '\u{fffd}'.to_string(),
            c => c.to_string(),
        })
        .collect()
}
