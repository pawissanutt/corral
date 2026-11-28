//! The Agents switcher (`Ctrl G`) and its head triggers: filter input, kind pills (`All`,
//! `Build`, `Code`, `Chat`), `Pinned` -> live `Build` / `Code` / `Chat` -> collapsible `Gone`
//! groups, existing status marks, activity preview lines, and compact actions.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use nsh_base::button as press_target;
use nsh_core::element::color as for_appearance;
use nsh_core::keymap::When;
use nsh_core::prelude::*;

use crate::model::agents::switcher::{
    AGENTS_CHORD, AGENTS_KEY, AGENTS_LABEL, Entry, KindFilter, NEW_ASSISTANT, NEW_ASSISTANT_NOTE,
    SWITCHER_EMPTY, SWITCHER_SUB, SWITCHER_SUB_PANE,
};
use crate::model::hue::Hue;
use crate::model::status::SessionState;
use crate::model::{Form, Id};
use crate::state::AppState;
use crate::ui::atoms::TOUCH_TARGET;
use crate::ui::composer::copyable_input;
use crate::ui::icons::{Icon, icon};
use crate::ui::kit::button::{ButtonKind, ButtonOptions, button_with};
use crate::ui::kit::filters::{Size as FilterSize, option as filter_option, track as filter_track};
use crate::ui::kit::hint::hinted;
use crate::ui::kit::marks::hue_ink;
use crate::ui::kit::overlay::{self, Modal};
use crate::ui::kit::status::session_mark;
use crate::ui::kit::text::dim;
use crate::ui::kit::walk::walk;
use crate::ui::term;
use crate::ui::tokens::{FONT_MONO, FONT_TEXT, Token, color, text_size};

/// What opens the Agents switcher where a page's head shows it: "Agents" with its chord (none
/// on the phone, which has no keyboard to press it on). The sidebars draw their own row in the
/// shell's colours.
pub fn agents_trigger(app: AppState, test_id: &'static str) -> AnyElement {
    button_with(
        app,
        AGENTS_LABEL,
        ButtonKind::Quiet,
        ButtonOptions {
            icon: Some(Icon::Agents),
            key_hint: Some(if app.form == Form::Terminal {
                AGENTS_CHORD
            } else {
                AGENTS_KEY
            }),
            ..ButtonOptions::default()
        },
        test_id,
        move || app.open_agents(),
    )
}

/// The Agents switcher over every page (`model::agents::switcher`). Escape, the scrim and the
/// chord again close it. A dialog on desktop, a sheet on the phone, the framed region over the
/// page in a terminal. test_id "agents" (`switch-filter`, `switch-kind-<slug>`, `switch-<id>`,
/// `switch-side-<id>`, `switch-pin-<id>`, `switch-gone-toggle`, `switch-new`).
pub fn switcher(app: AppState) -> AnyElement {
    overlay::modal_wide(
        app,
        680.0,
        move || app.switcher.get(),
        move || app.close_agents(),
        move || switcher_modal(app),
    )
}

#[derive(Default)]
struct VisibleRows {
    handles: Vec<ElementRef>,
    ids: Vec<Id>,
    preferred: Option<Id>,
}

fn switcher_modal(app: AppState) -> Modal {
    let shown = Rc::new(untracked(|| app.agents_switcher()));
    let query = signal(String::new());
    let kind = signal(KindFilter::All);
    let gone_open = signal(false);
    let visible = Rc::new(RefCell::new(VisibleRows::default()));
    let filter_ref = element_ref();
    let beside = crate::model::dock::supported(app.form);

    let filter_bar = filter_field(app, filter_ref, query, {
        let visible = visible.clone();
        move || {
            let preferred = visible.borrow().preferred.clone();
            if let Some(id) = preferred {
                app.switch_agent(id);
            } else if visible.borrow().ids.is_empty() {
                app.new_assistant();
            }
        }
    });

    let pills = kind_pills(app, shown.clone(), query, kind);

    if app.form == Form::Desktop {
        after_answer(move || filter_ref.focus());
    }
    if app.form != Form::Phone {
        let filter_focused = signal(false);
        filter_ref.on_focus_in(move || filter_focused.set(true));
        filter_ref.on_focus_out(move || filter_focused.set(false));
        let visible = visible.clone();
        on_key_with(
            "down",
            KeyOptions {
                when: When::Always,
                pass_through: true,
                ..KeyOptions::default()
            },
            move |_| {
                if filter_focused.get_untracked()
                    && let Some(handle) = visible.borrow().handles.first().copied()
                {
                    handle.focus();
                }
            },
        );
    }

    let list = {
        let shown = shown.clone();
        let visible = visible.clone();
        let initial_focus = app.form == Form::Terminal;
        dynamic(move || {
            let typed = query.get();
            let chosen_kind = kind.get();
            let expanded = gone_open.get();
            let shown = shown.clone();
            let visible = visible.clone();
            untracked(move || {
                build_rows(
                    app,
                    &shown,
                    chosen_kind,
                    &typed,
                    expanded,
                    gone_open,
                    &visible,
                    initial_focus,
                    beside,
                )
            })
        })
    };

    let gap = if app.form == Form::Terminal { 0.0 } else { 8.0 };
    Modal {
        test_id: "agents".into(),
        title: AGENTS_LABEL.into(),
        sub: Some(
            if beside {
                SWITCHER_SUB_PANE
            } else {
                SWITCHER_SUB
            }
            .into(),
        ),
        body: view()
            .gap(px(gap))
            .when(app.form == Form::Desktop, |body| body.min_h(px(380.0)))
            .child(filter_bar)
            .child(pills)
            .child(list)
            .into_element(),
        foot: None,
        done: None,
        confirm: None,
    }
}

#[expect(clippy::too_many_arguments)]
fn build_rows(
    app: AppState,
    shown: &crate::model::agents::Switcher,
    chosen_kind: KindFilter,
    typed: &str,
    expanded: bool,
    gone_open: Signal<bool>,
    visible: &Rc<RefCell<VisibleRows>>,
    initial_focus: bool,
    beside: bool,
) -> AnyElement {
    let view_model = shown.view(chosen_kind, typed, expanded);
    let mut walked = Vec::new();
    let mut ids: Vec<Id> = Vec::new();
    let mut rows: Vec<AnyElement> = Vec::new();
    let mut preferred = None;
    let mut first_entry = None;

    for group in &view_model.live_groups {
        rows.push(section_head(app, group.label));
        for entry in &group.entries {
            let handle = element_ref();
            if shown.selected.as_ref() == Some(&entry.id) {
                preferred = Some((entry.id.clone(), handle));
            }
            if first_entry.is_none() {
                first_entry = Some((entry.id.clone(), handle));
            }
            walked.push(handle);
            ids.push(entry.id.clone());
            rows.push(agent_row(app, entry, group.show_kind, false, handle));
        }
    }

    if !view_model.gone.is_empty() {
        let count = view_model.gone.len();
        let caret = if view_model.show_gone { "▾" } else { "▸" };
        let toggle_handle = element_ref();
        walked.push(toggle_handle);
        ids.push(Id::from(""));
        rows.push(gone_toggle(
            app,
            format!("{caret} Gone · {count} ended"),
            view_model.show_gone,
            toggle_handle,
            move || gone_open.update(|open| *open = !*open),
        ));
        if view_model.show_gone {
            for entry in &view_model.gone {
                let handle = element_ref();
                if shown.selected.as_ref() == Some(&entry.id) {
                    preferred = Some((entry.id.clone(), handle));
                }
                if first_entry.is_none() {
                    first_entry = Some((entry.id.clone(), handle));
                }
                walked.push(handle);
                ids.push(entry.id.clone());
                rows.push(agent_row(app, entry, true, true, handle));
            }
        }
    }

    if rows.is_empty() {
        let empty = if typed.trim().is_empty() {
            SWITCHER_EMPTY
        } else {
            "No matching sessions."
        };
        rows.push(dim(app, empty).into_element());
    }

    let new = element_ref();
    let new_row = switch_target(
        app,
        TargetFace {
            title: format!("+ {NEW_ASSISTANT}"),
            id: None,
            kind: None,
            project: None,
            age: None,
            ask: false,
            note: NEW_ASSISTANT_NOTE.to_owned(),
            mark: None,
            bold: false,
            dimmed: false,
            blocked: false,
        },
        new,
        "switch-new".to_owned(),
        move || app.new_assistant(),
    );
    rows.push(match app.form {
        Form::Terminal => new_row,
        _ => view()
            .mt(px(4.0))
            .pt(px(4.0))
            .border_t(px(1.0))
            .border_color(color(Token::Rule))
            .child(new_row)
            .into_element(),
    });
    walked.push(new);

    let chosen = preferred.or(first_entry);
    *visible.borrow_mut() = VisibleRows {
        handles: walked.clone(),
        ids: ids.clone(),
        preferred: chosen.as_ref().map(|(id, _)| id.clone()),
    };

    let focused = Rc::new(Cell::new(None::<usize>));
    for (index, handle) in walked.iter().enumerate() {
        let focused = focused.clone();
        handle.on_focus_in(move || focused.set(Some(index)));
    }
    if initial_focus {
        let focus_target = chosen.map(|(_, h)| h).unwrap_or(new);
        after_answer(move || focus_target.focus());
    }
    walk(walked);

    let options = KeyOptions {
        when: When::NotEditing,
        ..KeyOptions::default()
    };
    if beside {
        let (focused, ids) = (focused.clone(), ids.clone());
        on_key_with("s", options, move |_| {
            if let Some(id) = focused
                .get()
                .and_then(|at| ids.get(at))
                .filter(|id| !id.as_str().is_empty())
            {
                app.open_agent_beside(id.clone());
            }
        });
    }
    on_key_with("p", options, move |_| {
        if let Some(id) = focused
            .get()
            .and_then(|at| ids.get(at))
            .filter(|id| !id.as_str().is_empty())
        {
            app.toggle_agent_pin(id);
        }
    });

    view()
        .gap(px(if app.form == Form::Terminal { 0.0 } else { 2.0 }))
        .role(AccessibilityRole::List)
        .children(rows)
        .into_element()
}

fn filter_field(
    app: AppState,
    handle: ElementRef,
    query: Signal<String>,
    on_submit: impl Fn() + 'static,
) -> AnyElement {
    let form = app.form;
    let entry = copyable_input(app, Some(handle), move || query.get())
        .test_id("switch-filter")
        .label("Filter sessions")
        .placeholder("Filter by name, ID, project…")
        .on_change(move |typed: &str| query.set(typed.to_owned()))
        .on_submit(move |_: &str| on_submit())
        .flex_1()
        .min_w(px(0.0))
        .text_color(color(Token::Ink))
        .placeholder_color(move || {
            for_appearance(color(if form == Form::Terminal {
                Token::Ink3
            } else {
                Token::Ink4
            }))
        })
        .caret_color(move || for_appearance(color(Token::Ink)))
        .selection_color(move || for_appearance(color(Token::Sel)))
        .bg(AdaptiveColor::TRANSPARENT);
    match form {
        Form::Terminal => view()
            .flex_row()
            .items_center()
            .gap(term::cells(1.0))
            .border_b_1()
            .border_color(color(Token::Rule2))
            .child(dim(app, "/"))
            .child(entry.h(term::rows(1.0)))
            .into_element(),
        Form::Desktop | Form::Phone => {
            let (height, size) = if form == Form::Phone {
                (40.0, 15.0)
            } else {
                (32.0, text_size(form))
            };
            view()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .h(px(height))
                .px(px(10.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(color(Token::Rule2))
                .bg(color(Token::Bg))
                .focus_within(|s| s.border_color(color(Token::Focus)))
                .child(icon(Icon::Search, 14.0, color(Token::Ink3)))
                .child(
                    entry
                        .h(px(height))
                        .font_family(FONT_TEXT)
                        .text_size(px(size)),
                )
                .into_element()
        }
    }
}

fn kind_pills(
    app: AppState,
    shown: Rc<crate::model::agents::Switcher>,
    query: Signal<String>,
    kind: Signal<KindFilter>,
) -> AnyElement {
    dynamic(move || {
        let typed = query.get();
        let counts = shown.view(KindFilter::All, &typed, false).counts;
        untracked(move || {
            let options = KindFilter::ALL
                .into_iter()
                .zip(counts)
                .map(|(filter, count)| {
                    filter_option(
                        app,
                        FilterSize::Bar,
                        filter.label().to_owned(),
                        Some(count),
                        move || kind.get() == filter,
                        format!("switch-kind-{}", filter.slug()),
                        move || kind.set(filter),
                    )
                })
                .collect();
            filter_track(app, FilterSize::Bar, "Session kind", options)
        })
    })
    .into_element()
}

fn section_head(app: AppState, heading: &'static str) -> AnyElement {
    let words = text(heading.to_uppercase())
        .number_of_lines(1u32)
        .font_weight(FontWeight::BOLD)
        .text_color(color(Token::Ink3));
    match app.form {
        Form::Terminal => dim(app, heading)
            .font_weight(FontWeight::BOLD)
            .into_element(),
        _ => view()
            .pt(px(6.0))
            .pb(px(2.0))
            .child(
                words
                    .font_family(FONT_TEXT)
                    .text_size(px(10.5))
                    .letter_spacing(px(0.5)),
            )
            .into_element(),
    }
}

fn gone_toggle(
    app: AppState,
    label: String,
    expanded: bool,
    handle: ElementRef,
    on_press: impl Fn() + 'static,
) -> AnyElement {
    let row = press_target()
        .element_ref(&handle)
        .accessibility_label(label.clone())
        .on_press(move |_: &()| on_press())
        .cursor_pointer()
        .hover(|s| s.bg(color(Token::Hover)))
        .focus_visible(|s| s.bg(color(Token::Hover)));
    let face = match app.form {
        Form::Desktop => dim(app, label)
            .font_weight(FontWeight::SEMIBOLD)
            .font_size_text(11.5),
        _ => dim(app, label).font_weight(FontWeight::SEMIBOLD),
    };
    let inner = view()
        .test_id("switch-gone-toggle")
        .accessibility_state(move || AccessibilityState {
            expanded: Some(expanded),
            ..AccessibilityState::default()
        })
        .child(face);
    match app.form {
        Form::Terminal => row.h(term::rows(1.0)).px(term::cells(1.0)).child(inner),
        Form::Phone => row
            .min_h(px(TOUCH_TARGET))
            .px(px(6.0))
            .justify_center()
            .child(inner),
        Form::Desktop => row
            .h(px(28.0))
            .mt(px(4.0))
            .px(px(8.0))
            .rounded(px(6.0))
            .justify_center()
            .child(inner),
    }
    .into_element()
}

trait FontSizeExt {
    fn font_size_text(self, size: f32) -> Self;
}

impl FontSizeExt for Text {
    fn font_size_text(self, size: f32) -> Self {
        self.font_family(FONT_TEXT).text_size(px(size))
    }
}

/// One conversation: status icon, title/ID/project/age + activity preview, then side-pane & pin.
fn agent_row(
    app: AppState,
    entry: &Entry,
    show_kind: bool,
    dimmed: bool,
    handle: ElementRef,
) -> AnyElement {
    let id = entry.id.clone();
    let note = entry.doing.clone().unwrap_or_else(|| entry.note.clone());
    let open = switch_target(
        app,
        TargetFace {
            title: entry.title.clone(),
            id: Some(entry.id.to_string()),
            kind: show_kind.then(|| entry.kind.slug()),
            project: entry.project.clone(),
            age: entry.age.clone(),
            ask: entry.ask,
            note,
            mark: Some(session_mark(app, entry.state)),
            bold: entry.ask,
            dimmed,
            blocked: entry.state == SessionState::Blocked,
        },
        handle,
        format!("switch-{id}"),
        move || app.switch_agent(id.clone()),
    );
    view()
        .flex_row()
        .items_center()
        .gap(px(if app.form == Form::Terminal { 0.0 } else { 6.0 }))
        .child(view().flex_1().min_w(px(0.0)).child(open))
        .children(crate::model::dock::supported(app.form).then(|| {
            let id = entry.id.clone();
            icon_action(
                app,
                Icon::Split,
                crate::model::dock::OPEN_BESIDE,
                false,
                format!("switch-side-{id}"),
                move || app.open_agent_beside(id.clone()),
            )
        }))
        .child(pin_toggle(app, entry.id.clone()))
        .into_element()
}

/// Icon-only Pin / Unpin toggle highlighted while pinned.
fn pin_toggle(app: AppState, id: Id) -> AnyElement {
    dynamic(move || {
        let pinned = app.agent_pinned(id.as_str());
        let id = id.clone();
        untracked(move || {
            let label = if pinned { "Unpin" } else { "Pin" };
            icon_action(
                app,
                Icon::Pin,
                label,
                pinned,
                format!("switch-pin-{id}"),
                move || app.toggle_agent_pin(&id),
            )
        })
    })
    .into_element()
}

/// Large icon action button inside switcher rows (34x34px w/ 18px icon on Desktop; 44x44px w/ 20px on Phone).
fn icon_action(
    app: AppState,
    glyph: Icon,
    label: &'static str,
    active: bool,
    test_id: String,
    on_press: impl Fn() + 'static,
) -> AnyElement {
    if app.form == Form::Terminal {
        return button_with(
            app,
            label,
            if active {
                ButtonKind::Ghost
            } else {
                ButtonKind::Quiet
            },
            ButtonOptions {
                icon: Some(glyph),
                icon_only: true,
                ..ButtonOptions::default()
            },
            test_id,
            on_press,
        );
    }
    let phone = app.form == Form::Phone;
    let (box_size, icon_size, radius) = if phone {
        (44.0, 20.0, 10.0)
    } else {
        (34.0, 18.0, 7.0)
    };
    let ink = if active {
        color(Token::Ink)
    } else {
        color(Token::Ink2)
    };
    let target = press_target()
        .on_press(move |_: &()| on_press())
        .accessibility_label(label)
        .size(px(box_size))
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(radius))
        .cursor_pointer()
        .when(active, |b| {
            b.bg(color(Token::Hover))
                .border_1()
                .border_color(color(Token::Rule2))
        })
        .hover(|s| s.bg(color(Token::Hover)))
        .active(|s| s.bg(color(Token::Sel)))
        .focus_visible(|s| {
            s.outline(px(2.0))
                .outline_color(color(Token::Focus))
                .outline_offset(px(1.0))
        })
        .child(view().test_id(&test_id).child(icon(glyph, icon_size, ink)));
    if phone {
        target.into_element()
    } else {
        hinted(app, target, label)
    }
}

struct TargetFace {
    title: String,
    id: Option<String>,
    kind: Option<&'static str>,
    project: Option<String>,
    age: Option<String>,
    ask: bool,
    note: String,
    mark: Option<AnyElement>,
    bold: bool,
    dimmed: bool,
    blocked: bool,
}

/// A switcher row: leading status mark + line 1 (title, id, kind, project, age) + line 2 preview.
fn switch_target(
    app: AppState,
    face: TargetFace,
    handle: ElementRef,
    test_id: String,
    on_press: impl Fn() + 'static,
) -> AnyElement {
    let spoken = match (&face.id, &face.project) {
        (Some(id), Some(project)) => format!("{}, {}, {}, {}", face.title, id, project, face.note),
        (Some(id), None) => format!("{}, {}, {}", face.title, id, face.note),
        _ => format!("{}, {}", face.title, face.note),
    };
    let title_color = if face.dimmed {
        color(Token::Ink2)
    } else {
        color(Token::Ink)
    };
    let words = text(face.title)
        .number_of_lines(1u32)
        .truncate()
        .min_w(px(0.0))
        .flex_shrink(1.0)
        .font_weight(if face.bold {
            FontWeight::BOLD
        } else {
            FontWeight::SEMIBOLD
        })
        .text_color(title_color);
    let note_color = if face.blocked && !face.dimmed && app.form != Form::Terminal {
        hue_ink(Hue::You)
    } else if face.dimmed {
        color(Token::Ink4)
    } else {
        color(Token::Ink3)
    };
    let note = dim(app, face.note)
        .number_of_lines(1u32)
        .truncate()
        .min_w(px(0.0))
        .text_color(note_color);
    let row = press_target()
        .on_press(move |_: &()| on_press())
        .element_ref(&handle)
        .accessibility_label(spoken)
        .cursor_pointer()
        .hover(|s| s.bg(color(Token::Hover)))
        .focus_visible(|s| s.bg(color(Token::Hover)));

    if app.form == Form::Terminal {
        return row
            .h(term::rows(1.0))
            .px(term::cells(1.0))
            .child(
                view()
                    .test_id(&test_id)
                    .flex_row()
                    .items_center()
                    .gap(term::cells(1.0))
                    .flex_1()
                    .min_w(px(0.0))
                    .children(face.mark)
                    .child(words)
                    .children(face.id.map(|id| dim(app, id).flex_shrink_0()))
                    .child(note.flex_1()),
            )
            .into_element();
    }

    let phone = app.form == Form::Phone;
    let id_el = face.id.map(|id| {
        text(id)
            .number_of_lines(1u32)
            .flex_shrink_0()
            .font_family(FONT_MONO)
            .text_size(px(if phone { 12.5 } else { 11.5 }))
            .text_color(color(if face.dimmed {
                Token::Ink4
            } else {
                Token::Ink3
            }))
            .into_element()
    });
    let mut meta_parts = Vec::new();
    if let Some(kind) = face.kind {
        meta_parts.push(kind.to_owned());
    }
    if let Some(project) = face.project {
        meta_parts.push(project);
    }
    if face.ask {
        meta_parts.push("Ask".to_owned());
    }
    let meta_el = (!meta_parts.is_empty()).then(|| {
        dim(app, meta_parts.join(" · "))
            .number_of_lines(1u32)
            .flex_shrink_0()
            .font_family(FONT_TEXT)
            .text_size(px(if phone { 12.5 } else { 11.5 }))
            .text_color(color(Token::Ink3))
            .into_element()
    });
    let age_el = face.age.map(|age| {
        text(age)
            .number_of_lines(1u32)
            .flex_shrink_0()
            .font_family(FONT_MONO)
            .tabular_nums()
            .text_size(px(if phone { 12.0 } else { 11.0 }))
            .text_color(color(Token::Ink4))
            .into_element()
    });

    let line1 = view()
        .flex_row()
        .items_center()
        .min_w(px(0.0))
        .gap(px(6.0))
        .child(
            words
                .font_family(FONT_TEXT)
                .text_size(px(if phone { 15.0 } else { 13.5 })),
        )
        .children(id_el)
        .children(meta_el)
        .child(view().flex_1().min_w(px(0.0)))
        .children(age_el);

    let body = view()
        .flex_1()
        .min_w(px(0.0))
        .gap(px(if phone { 2.0 } else { 1.0 }))
        .child(line1)
        .child(note);

    let content = view()
        .test_id(&test_id)
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .min_w(px(0.0))
        .children(face.mark)
        .child(body);

    if phone {
        row.justify_center()
            .min_h(px(TOUCH_TARGET + 6.0))
            .py(px(6.0))
            .px(px(4.0))
            .child(content)
    } else {
        row.px(px(10.0)).py(px(8.0)).rounded(px(6.0)).child(content)
    }
    .into_element()
}
