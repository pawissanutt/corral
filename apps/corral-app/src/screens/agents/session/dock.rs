//! Above the composer, each only while it has content, in the terminal UI's order
//! (`session::Dock`): the docked choice the owner opened (a build's exit choice, a child's
//! question, a proposed board plan; a plan review's card is `plan_review`'s), every other waiting choice as one line (`▲ docs asks: … ·
//! Alt+A to answer`, up to three, then `+n more`) that opens it when pressed; where a chosen exit
//! stands; the owner questions; the queue, one header line that unfolds to its rows with small
//! Edit, ↑, ↓ and Remove controls (not on the phone); where the read of the waiting cards stands
//! and why they cannot be answered from here. The dock never takes more than 45 % of the
//! window's height, nor so much that the tab's content keeps less than 240 pt: past that it
//! scrolls. Also the bar standing in the composer's place while the session takes no message,
//! with Resume or Relaunch where the host can start again.
//! test ids `session-dock`, `dock-<card>`, `session-queue`, `btn-queue-toggle`, `queue-<n>`,
//! `btn-queue-<edit|up|down|remove>-<n>`, `btn-cards-retry`.

use nsh_base::{menu, menu_item};
use nsh_core::prelude::*;

use crate::model::Form;
use crate::model::hue::Hue;
use crate::model::session::{
    Action, Dock, Focus, HostBar, QueueControl, QueueDock, QueueItem, SessionPage,
};
use crate::state::AppState;
use crate::ui::kit::button::{ButtonKind, button, menu_trigger};
use crate::ui::kit::marks::hue_ink;
use crate::ui::kit::overlay::counted;
use crate::ui::term;
use crate::ui::tokens::{FONT_TEXT, Token, color};

use super::super::run;
use super::body::conversation;
use super::header::popup;
use super::{cards, exit, plan_review, proposals};

/// The phone's least touch target.
const TARGET: f32 = 44.0;
/// The dock's share of the window's height, at most.
const SHARE: f32 = 0.45;
/// What the tab's content keeps at least, and what the page's head, tabs, composer and status
/// take besides the dock.
const CONTENT_MIN: f32 = 240.0;
const FRAME: f32 = 300.0;
/// The least the dock may scroll within.
const DOCK_MIN: f32 = 96.0;

/// The dock: its items stay mounted and follow their own parts; the whole is hidden while none
/// shows. The model gives the phone a queue for an ACP session and a compacting one, whose
/// composer offers Queue there instead of Steer, and while the owner's follow-ups wait;
/// elsewhere what waits is said by the composer's last-send line.
/// `measured`: its cards keep to the transcript's measure (the page), its rule edge to edge.
pub(super) fn dock(app: AppState, page: Memo<SessionPage>, measured: bool) -> AnyElement {
    let form = app.form;
    let dock = computed(move || page.with(|p| p.dock.clone()));
    let proposed = proposals::found(app, page);
    let any = computed(move || {
        page.with(|p| p.exit.is_some())
            || proposed.with(|(_, found, _)| !found.is_empty())
            || dock.with(|d| {
                d.queue.is_some()
                    || d.permission_receipt.is_some()
                    || d.choice.is_some()
                    || d.plan.is_some()
                    || d.decision.is_some()
                    || !d.waiting.is_empty()
                    || d.questions.is_some()
                    || d.read.is_some()
                    || d.inert.is_some()
            })
    });
    let queue = queue(app, page);
    let expanded = signal(false);
    effect(move || {
        let opened =
            dock.with(|d| d.choice.is_some() || d.answer.is_some() || d.decision.is_some());
        if opened && expanded.get_untracked() {
            expanded.set(false);
        }
    });
    let column = view()
        .test_id("session-dock")
        .gap(px(if form == Form::Terminal { 0.0 } else { 6.0 }))
        .child(cards::choice(app, page))
        .child(dynamic(move || {
            let receipt = dock.with(|d| d.permission_receipt.clone())?;
            Some(untracked(|| {
                cards::quiet(form, receipt)
                    .test_id("acp-permission-receipt")
                    .into_element()
            }))
        }))
        .child(plan_review::choices(app, page))
        .child(attention_tray(app, dock, expanded))
        .child(proposals::lines(app, proposed))
        .child(exit::progress(app, page))
        .child(queue)
        .child(reading(app, dock))
        .child(inert(app, dock));
    let column = match form {
        Form::Terminal => column.px(term::cells(1.0)),
        Form::Desktop => column.px(px(18.0)).pt(px(8.0)).pb(px(2.0)),
        Form::Phone => column.px(px(16.0)).pt(px(8.0)),
    };
    // An opened card and the queue scroll within the dock's share of the window, so the tab's
    // content keeps its room.
    // Where the page is short the dock gives way, scrolling, before the conversation does.
    let shown = scroll()
        .flex_shrink(1.0)
        .min_h(px(0.0))
        .max_h(move || {
            let height = window().height.0;
            px((height * SHARE)
                .min(height - CONTENT_MIN - FRAME)
                .max(DOCK_MIN))
        })
        .child(conversation(app, measured, column.into_element()));
    let shell = match form {
        Form::Terminal => view().child(term::hrule()).child(shown),
        Form::Desktop => view()
            .border_t(px(1.0))
            .border_color(color(Token::Rule))
            .child(shown),
        Form::Phone => view().child(shown),
    };
    shell
        .flex_shrink(1.0)
        .min_h(px(0.0))
        .style_when(move || !any.get(), |s| s.hidden())
        .into_element()
}

/// Words at the dock's size in `ink`, one line.
fn words(form: Form, content: String, ink: AdaptiveColor) -> Text {
    let words = text(content)
        .number_of_lines(1u32)
        .truncate()
        .text_color(ink);
    match form {
        Form::Terminal => words,
        Form::Desktop => words.font_family(FONT_TEXT).text_size(px(12.5)),
        Form::Phone => words.font_family(FONT_TEXT).text_size(px(14.0)),
    }
}

/// A head in quiet spaced capitals: `Queue · 2 waiting`.
fn head(form: Form, content: String) -> Text {
    let head = text(content)
        .number_of_lines(1u32)
        .truncate()
        .font_weight(FontWeight::BOLD)
        .text_color(color(Token::Ink3));
    match form {
        Form::Terminal => head,
        _ => head
            .font_family(FONT_TEXT)
            .text_size(px(11.0))
            .letter_spacing(px(0.4)),
    }
}

#[derive(Clone, PartialEq)]
struct TrayItem {
    id: String,
    label: String,
    note: Option<String>,
    action: Option<Action>,
}

/// Waiting choices and owner questions collapsed into one compact 36-44pt Attention Tray (`1/N`),
/// expandable on demand (`All N`) so stacked orange banners never crush the conversation.
fn attention_tray(app: AppState, dock: Memo<Dock>, expanded: Signal<bool>) -> AnyElement {
    let form = app.form;
    let items = computed(move || {
        dock.with(|d| {
            let open = d.answer.as_ref().map(|a| a.card.as_str());
            let mut list: Vec<TrayItem> = Vec::new();
            let mut extra: Vec<String> = Vec::new();
            if let Some(questions) = &d.questions {
                for q in &questions.items {
                    if Some(q.card.as_str()) != open {
                        list.push(TrayItem {
                            id: q.id.clone(),
                            label: q.label.clone(),
                            note: q.note.clone(),
                            action: q.action.clone(),
                        });
                    }
                }
                if let Some(more) = &questions.more {
                    extra.push(more.clone());
                }
            }
            for w in &d.waiting {
                list.push(TrayItem {
                    id: w.id.clone(),
                    label: w.text.clone(),
                    note: None,
                    action: Some(w.action.clone()),
                });
            }
            if let Some(more) = &d.more {
                extra.push(more.clone());
            }
            (list, extra)
        })
    });
    dynamic(move || {
        let (list, extra) = items.get();
        let total = list.len();
        if total == 0 {
            return None;
        }
        let open = expanded.get();
        Some(untracked(move || {
            if !open {
                return collapsed_tray(app, form, &list[0], total, expanded);
            }
            expanded_tray(app, form, &list, &extra, total, expanded)
        }))
    })
    .into_element()
}

fn collapsed_tray(
    app: AppState,
    form: Form,
    lead: &TrayItem,
    total: usize,
    expanded: Signal<bool>,
) -> AnyElement {
    let badge_text = if total > 1 {
        format!("▲ 1/{total}")
    } else {
        "▲".to_owned()
    };
    let badge = words(form, badge_text, hue_ink(Hue::You))
        .font_weight(FontWeight::BOLD)
        .flex_shrink_0();
    let label = match &lead.note {
        Some(note) => format!("{} · {note}", lead.label),
        None => lead.label.clone(),
    };
    let title = words(form, label.clone(), color(Token::Ink))
        .flex_1()
        .min_w(px(0.0));
    let cue = (form == Form::Desktop && lead.action.is_some()).then(|| {
        words(form, "Alt+A".to_owned(), color(Token::Ink3))
            .flex_shrink_0()
            .into_element()
    });
    let lead_btn = view()
        .test_id(&lead.id)
        .flex_row()
        .flex_1()
        .min_w(px(0.0))
        .items_center()
        .gap(px(8.0))
        .child(title)
        .children(cue);
    let lead_btn = match &lead.action {
        Some(action) => {
            let action = action.clone();
            lead_btn
                .role(AccessibilityRole::Button)
                .label(label)
                .cursor_pointer()
                .on_press(move || run(app, action.clone()))
        }
        None => lead_btn,
    };
    let toggle = (total > 1).then(|| {
        button(
            app,
            format!("All {total} ▾"),
            ButtonKind::Ghost,
            "btn-dock-all",
            move || expanded.set(true),
        )
    });
    let row = view()
        .test_id("session-questions")
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .when(form == Form::Phone, |r| r.min_h(px(TARGET)))
        .child(badge)
        .child(lead_btn)
        .children(toggle);
    match form {
        Form::Terminal => row.into_element(),
        Form::Desktop | Form::Phone => row
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(8.0))
            .bg(color(Token::YouBg))
            .border_1()
            .border_color(color(Token::You).opacity(0.45))
            .into_element(),
    }
}

fn expanded_tray(
    app: AppState,
    form: Form,
    list: &[TrayItem],
    extra: &[String],
    total: usize,
    expanded: Signal<bool>,
) -> AnyElement {
    let top = view()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .child(
            words(form, format!("▲ {total} waiting on you"), hue_ink(Hue::You))
                .font_weight(FontWeight::SEMIBOLD)
                .flex_1()
                .min_w(px(0.0)),
        )
        .child(button(
            app,
            "Hide ▴",
            ButtonKind::Quiet,
            "btn-dock-all",
            move || expanded.set(false),
        ));
    let rows: Vec<AnyElement> = list
        .iter()
        .map(|item| {
            let spoken = match &item.note {
                Some(note) => format!("{}, {note}", item.label),
                None => item.label.clone(),
            };
            let line = view()
                .test_id(&item.id)
                .gap(px(1.0))
                .child(words(form, item.label.clone(), color(Token::Ink)))
                .children(
                    item.note
                        .clone()
                        .map(|note| words(form, note, color(Token::Ink3))),
                );
            let line = match &item.action {
                Some(action) => {
                    let action = action.clone();
                    line.role(AccessibilityRole::Button)
                        .label(spoken)
                        .cursor_pointer()
                        .on_press(move || run(app, action.clone()))
                }
                None => line,
            };
            match form {
                Form::Terminal => line.pl(term::cells(2.0)).into_element(),
                Form::Desktop => line
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .hover(|s| s.bg(color(Token::Hover)))
                    .into_element(),
                Form::Phone => line
                    .min_h(px(TARGET))
                    .justify_center()
                    .px(px(4.0))
                    .active(|s| s.bg(color(Token::Hover)))
                    .into_element(),
            }
        })
        .collect();
    let card = view()
        .test_id("session-questions")
        .gap(px(if form == Form::Terminal { 0.0 } else { 2.0 }))
        .child(top)
        .children(rows)
        .children(
            extra
                .iter()
                .map(|more| words(form, more.clone(), color(Token::Ink3)).into_element()),
        );
    match form {
        Form::Terminal => card.into_element(),
        Form::Desktop | Form::Phone => card
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(8.0))
            .bg(color(Token::YouBg))
            .border_1()
            .border_color(color(Token::You).opacity(0.45))
            .into_element(),
    }
}

/// The queue: one header line (`Queue · 2 waiting`, its clause and `+k more`, `▸`/`▾`) that
/// folds and unfolds it; unfolded, each owner item in delivery order (steers first) with its
/// controls, then input from other sources as one read-only line. While the page gives the queue
/// the keys, its first control has them.
fn queue(app: AppState, page: Memo<SessionPage>) -> AnyElement {
    let shown = computed(move || page.with(|p| p.dock.queue.clone()));
    let keyed = computed(move || page.with(|p| p.focus == Focus::Queue));
    dynamic(move || {
        let queue = shown.get()?;
        Some(untracked(|| queue_face(app, queue, keyed)))
    })
}

fn queue_face(app: AppState, queue: QueueDock, keyed: Memo<bool>) -> AnyElement {
    let form = app.form;
    let first = element_ref();
    effect(move || {
        if keyed.get() {
            after_answer(move || first.focus());
        }
    });
    let mut said = queue.header.clone();
    said.extend(queue.clause.clone());
    let toggle = queue.toggle.clone();
    let caret = if queue.open { "▾" } else { "▸" };
    let top = view()
        .test_id("btn-queue-toggle")
        .role(AccessibilityRole::Button)
        .label(format!(
            "{said}, {}",
            if queue.open { "fold" } else { "show" }
        ))
        .accessibility_state(AccessibilityState {
            expanded: Some(queue.open),
            ..AccessibilityState::default()
        })
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .cursor_pointer()
        .on_press(move || run(app, toggle.clone()))
        .when(form == Form::Phone, |row| row.min_h(px(TARGET)))
        .child(head(form, caret.to_owned()).flex_shrink_0())
        .child(head(form, said).flex_1().min_w(px(0.0)))
        .children(queue.more.clone().map(|more| head(form, more)));
    let rows: Vec<AnyElement> = if queue.open {
        queue
            .items
            .into_iter()
            .enumerate()
            .map(|(at, item)| row(app, item, (at == 0).then_some(first)))
            .collect()
    } else {
        Vec::new()
    };
    let foreign = queue
        .foreign
        .filter(|_| queue.open)
        .map(|foreign| words(form, foreign, color(Token::Ink3)).into_element());
    view()
        .test_id("session-queue")
        .role(AccessibilityRole::List)
        .label("Queue")
        .gap(px(if form == Form::Terminal { 0.0 } else { 1.0 }))
        .child(top)
        .children(rows)
        .children(foreign)
        .into_element()
}

/// One queued item: `▌`, its place, its receiver, `steer ·` before a steer, the text cut to a
/// line, `…` while a change to it is in flight, then its controls (a `⋯` menu on the phone).
fn row(app: AppState, item: QueueItem, first: Option<ElementRef>) -> AnyElement {
    let form = app.form;
    let mut lead = format!("▌{} {}", item.index, item.to);
    if item.steer {
        lead.push_str("  steer ·");
    }
    let busy = item
        .busy
        .then(|| words(form, "…".to_owned(), color(Token::Ink3)));
    let controls = if form == Form::Phone {
        (!item.controls.is_empty()).then(|| row_menu(app, &item))
    } else {
        let mut handle = first;
        let pressed: Vec<AnyElement> = item
            .controls
            .iter()
            .map(|control| {
                // The first control that runs takes the keys when the queue is given them.
                let focus = control.action.is_some().then(|| handle.take()).flatten();
                control_button(app, control, focus)
            })
            .collect();
        (!pressed.is_empty()).then(|| {
            view()
                .flex_row()
                .flex_shrink_0()
                .items_center()
                .gap(px(if form == Form::Terminal { 8.0 } else { 4.0 }))
                .children(pressed)
                .into_element()
        })
    };
    view()
        .test_id(&item.id)
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .when(form == Form::Phone, |row| row.min_h(px(TARGET)))
        .when(form == Form::Desktop, |row| row.min_h(px(22.0)))
        .child(words(form, lead, color(Token::Ink3)).flex_shrink_0())
        .child(
            words(form, item.text, color(Token::Ink))
                .flex_1()
                .min_w(px(0.0)),
        )
        .children(busy)
        .children(controls)
        .into_element()
}

/// A queue control, one text line high: quiet words (Remove in the failure colour), muted and
/// inert while the host would refuse it or a change is in flight.
fn control_button(app: AppState, control: &QueueControl, focus: Option<ElementRef>) -> AnyElement {
    let form = app.form;
    let action = control.action.clone();
    let enabled = action.is_some();
    let ink = match (enabled, control.danger) {
        (false, _) => color(Token::Ink4),
        (true, true) => hue_ink(Hue::Fail),
        (true, false) => color(Token::Ink2),
    };
    let handle = focus.unwrap_or_else(element_ref);
    let face = text(control.label).number_of_lines(1u32).text_color(ink);
    let face = match form {
        Form::Terminal => face,
        _ => face.font_family(FONT_TEXT).text_size(px(11.5)),
    };
    let pressed = view()
        .element_ref(&handle)
        .test_id(&control.id)
        .role(AccessibilityRole::Button)
        .label(control.words)
        .accessibility_state(AccessibilityState {
            disabled: !enabled,
            ..AccessibilityState::default()
        })
        .flex_row()
        .flex_shrink_0()
        .items_center()
        .focusable(enabled)
        .when(enabled, |pressed| {
            pressed.cursor_pointer().on_press(move || {
                if let Some(action) = &action {
                    run(app, action.clone());
                }
            })
        });
    match form {
        Form::Terminal => pressed
            .child(term::focus_cell(term::focus_of(handle)))
            .child(face)
            .into_element(),
        _ => pressed
            .px(px(4.0))
            .h(px(18.0))
            .rounded(px(4.0))
            .hover(|s| s.bg(color(Token::Hover)))
            .focus_visible(|s| {
                s.outline(px(2.0))
                    .outline_color(color(Token::Focus))
                    .outline_offset(px(1.0))
            })
            .child(face)
            .into_element(),
    }
}

/// The phone's `⋯` menu of a queued item: Edit, Move up, Move down, Remove.
fn row_menu(app: AppState, item: &QueueItem) -> AnyElement {
    let entries: Vec<AnyElement> = item
        .controls
        .iter()
        .map(|control| {
            let action = control.action.clone();
            let enabled = action.is_some();
            let words = text(control.words)
                .font_family(FONT_TEXT)
                .text_size(px(16.0))
                .text_color(if control.danger && enabled {
                    hue_ink(Hue::Fail)
                } else if enabled {
                    color(Token::Ink)
                } else {
                    color(Token::Ink3)
                });
            menu_item()
                .accessibility_label(control.words)
                .disabled(!enabled)
                .on_select(move || {
                    if let Some(action) = &action {
                        run(app, action.clone());
                    }
                })
                .child(
                    view()
                        .test_id(&control.id)
                        .min_h(px(TARGET + 4.0))
                        .justify_center()
                        .px(px(18.0))
                        .child(words),
                )
                .into_element()
        })
        .collect();
    menu()
        .popup_style(popup(app.form))
        .backdrop_style(|s| s.bg(color(Token::Shell).opacity(0.5)))
        .on_open_change(counted(app))
        .trigger(menu_trigger(
            app,
            "⋯",
            "Queued input actions",
            &format!("btn-queue-menu-{}", item.index - 1),
        ))
        .child(view().children(entries))
        .into_element()
}

/// Where the read of the waiting cards stands while one is not read, with Retry after a
/// failure.
fn reading(app: AppState, dock: Memo<Dock>) -> AnyElement {
    let form = app.form;
    let read = computed(move || dock.with(|d| d.read.clone()));
    dynamic(move || {
        read.get().map(|read| {
            untracked(|| {
                let retry = read.retry.map(|action| {
                    button(
                        app,
                        "Retry",
                        ButtonKind::Quiet,
                        "btn-cards-retry",
                        move || run(app, action.clone()),
                    )
                });
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        words(form, read.words, cards::tint(read.hue))
                            .flex_1()
                            .min_w(px(0.0)),
                    )
                    .children(retry)
                    .into_element()
            })
        })
    })
}

/// Why the cards cannot be answered from here now (`answer when corrald is back`).
fn inert(app: AppState, dock: Memo<Dock>) -> AnyElement {
    let form = app.form;
    let why = computed(move || dock.with(|d| d.inert.clone()));
    dynamic(move || {
        why.get()
            .map(|why| untracked(|| words(form, why, color(Token::Ink3)).into_element()))
    })
}

/// The bar in the composer's place: why the session takes no message, and Resume or Relaunch
/// where its host can be started again here. `measured`: its words keep to the transcript's
/// measure (the page), its band edge to edge.
pub(super) fn host_bar(app: AppState, bar: Memo<Option<HostBar>>, measured: bool) -> AnyElement {
    let form = app.form;
    dynamic(move || {
        bar.get().map(|bar| {
            untracked(|| {
                let action = bar.action.map(|(label, action)| {
                    button(
                        app,
                        label,
                        ButtonKind::Primary,
                        format!("btn-{}", label.to_lowercase()),
                        move || run(app, action.clone()),
                    )
                });
                let line = view()
                    .test_id("session-host-bar")
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(12.0))
                    .child(view().flex_1().min_w(px(0.0)).child(words(
                        form,
                        bar.text,
                        hue_ink(Hue::Neutral),
                    )))
                    .children(action);
                match form {
                    Form::Terminal => view()
                        .flex_none()
                        .child(term::hrule())
                        .child(line.px(term::cells(1.0)))
                        .into_element(),
                    Form::Desktop => view()
                        .flex_none()
                        .border_t(px(1.0))
                        .border_color(color(Token::Rule))
                        .bg(color(Token::Surface))
                        .child(conversation(
                            app,
                            measured,
                            line.px(px(18.0)).py(px(10.0)).into_element(),
                        ))
                        .into_element(),
                    Form::Phone => line.flex_none().px(px(16.0)).py(px(10.0)).into_element(),
                }
            })
        })
    })
    .into_element()
}
