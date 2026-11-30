//! The time guide over the lanes chart, on desktop, web and phone: a vertical line across every
//! lane at the instant read, the instant's time at its head and, on desktop, a card beside it
//! saying what the lane under the pointer was doing then (`model::timeline::read`). The mouse
//! reads the instant it points at, and leaving the chart drops that reading; a phone's tap on a
//! lane, or the keys once the chart has the focus (← → step, Page Up / Page Down to the
//! previous or next recorded change, Home / End, + − zoom, 0 fit, Escape unpin), pin an instant
//! that stays until unpinned, read on the selected lane. The readout line over the chart says
//! the same in words on every form. Positions are the chart's own: the guide maps them through
//! the layout drawn, so zoom, filters, scrolling and resizing move it with the lanes. Test ids
//! "timeline-plot", "timeline-readout", "timeline-annotation", "btn-guide-unpin".

use std::rc::Rc;

use nsh_core::canvas::CanvasTextAlign;
use nsh_core::keymap::Keystroke;
use nsh_core::prelude::*;

use super::chart::DOT;
use super::shown::Shown;
use crate::model::Form;
use crate::model::timeline::{self, Layout, Reading};
use crate::state::AppState;
use crate::ui::chart::{AXIS_ADVANCE, AXIS_SIZE, ink, mono_font};
use crate::ui::kit::button::{ButtonKind, button};
use crate::ui::tokens::{FONT_TEXT, Token, color};

/// The desktop card's width, and its distance from the line.
const CARD: f32 = 280.0;
const CARD_GAP: f32 = 12.0;
/// Room under the last lane the line stops short of (the now caption's).
const FOOT: f32 = 18.0;
/// What the readout says while nothing is read.
const PROMPT: &str = "Point at the lanes to read an instant, or focus the chart: ← → step, \
                      Page Up / Page Down jump to a recorded change, + − zoom, 0 fits.";
const PROMPT_PHONE: &str = "Tap a lane to read that instant.";

/// The instant read and where the guide stands for it.
#[derive(Debug, Clone, PartialEq)]
struct Guide {
    reading: Reading,
    x: f32,
    /// The pointer's height, else the read lane's.
    y: f32,
    width: f32,
    height: f32,
    top: f32,
    /// Read under the pointer rather than pinned.
    hovered: bool,
}

/// What the frame reads: the page's content, the layout drawn and how often the page scrolled.
pub(super) type Sources = (Memo<Shown>, Memo<Option<Rc<Layout>>>, Signal<u32>);

/// The chart (`chart`, laid out as `laid`) inside the frame that reads the pointer and keys,
/// with the readout line over it and the guide over the lanes.
pub(super) fn frame(
    app: AppState,
    (data, laid, scrolled): Sources,
    chart: AnyElement,
) -> AnyElement {
    let hover: Signal<Option<(f32, f32)>> = signal(None);
    // The pointer's place is the plot's own: once the page scrolls under a pointer that stays
    // put, that place shows another instant and lane, so the reading goes until it moves again.
    let seen = std::cell::Cell::new(scrolled.get_untracked());
    effect(move || {
        let now = scrolled.get();
        if seen.replace(now) != now {
            untracked(|| hover.set(None));
        }
    });
    let guide = computed(move || read_guide(app, data, laid.get()?, hover.get()));
    let keys = [
        "left", "right", "home", "end", "pageup", "pagedown", "plus", "shift+=", "minus", "0",
    ]
    .into_iter()
    .filter_map(|key| Keystroke::parse_with(key, false).ok());
    let plot = view()
        .test_id("timeline-plot")
        .relative()
        .w_full()
        .rounded(px(4.0))
        .on_mouse_move(move |event: &MouseEvent| {
            let at = (event.position.x.0, event.position.y.0);
            if hover.get_untracked() != Some(at) {
                hover.set(Some(at));
            }
        })
        .on_mouse_leave(move |_: &MouseEvent| hover.set(None))
        .focusable(true)
        .focus_visible(|s| {
            s.outline(px(2.0))
                .outline_color(color(Token::Focus))
                .outline_offset(px(2.0))
        })
        .capture_keys(KeyCapture::keys(keys))
        .on_key_down(move |event: &KeyEvent| {
            // A key moves the pinned instant, which shows only once the pointer's gives way.
            if hover.get_untracked().is_some() {
                hover.set(None);
            }
            key(app, data, event.key.as_ref());
        })
        .role(AccessibilityRole::Group)
        .label("Lanes chart. Left and right read an instant; plus and minus zoom.")
        .child(chart)
        .child(dynamic(move || {
            let guide = guide.get()?;
            Some(untracked(|| overlay(app, guide)))
        }));
    view()
        .gap(px(6.0))
        .child(readout(app, guide))
        .child(plot)
        .into_element()
}

/// What the guide reads: the pointer's instant on the lane under it, else the pinned instant
/// on the selected lane, while it is inside the interval drawn.
fn read_guide(
    app: AppState,
    data: Memo<Shown>,
    layout: Rc<Layout>,
    hover: Option<(f32, f32)>,
) -> Option<Guide> {
    let pointed = hover.and_then(|(x, y)| {
        let at = layout.minute_at(x)?;
        Some((at, layout.lane_at(y).map(|lane| lane.id.clone()), Some(y)))
    });
    let hovered = pointed.is_some();
    let (at, lane, y) = match pointed {
        Some(pointed) => pointed,
        None => {
            let (cursor, selected) = app
                .timeline
                .with(|state| (state.cursor, state.selected.clone()));
            let at = cursor.filter(|at| (layout.start..=layout.end).contains(at))?;
            let lane = selected.filter(|id| layout.lanes.iter().any(|lane| lane.id == *id));
            (at, lane, None)
        }
    };
    // A recorded instant is read within the reach of its drawn mark.
    // Only the pointer reads by reach; a pinned instant reads its own minute.
    let slack = if hovered {
        layout.minutes_in(DOT / 2.0)
    } else {
        0
    };
    let reading = data.with(|shown| {
        let (plot, window) = (shown.filtered.as_ref()?, shown.window.as_ref()?);
        Some(
            app.feed
                .with(|feed| timeline::read(plot, (at, lane.as_deref()), slack, window, feed)),
        )
    })?;
    let lane_y = reading
        .lane
        .as_ref()
        .and_then(|id| layout.lanes.iter().find(|lane| lane.id == *id))
        .map(|lane| lane.y);
    Some(Guide {
        x: layout.x_of(at),
        y: y.or(lane_y).unwrap_or(layout.top),
        width: layout.width,
        height: layout.height,
        top: layout.top,
        hovered,
        reading,
    })
}

/// The chart's keys: they move, jump, zoom or unpin the instant read, never the selection.
fn key(app: AppState, data: Memo<Shown>, key: &str) {
    let Some((bounds, plot)) = untracked(|| {
        data.with(|shown| Some((shown.lens.as_ref()?.bounds, shown.filtered.clone()?)))
    }) else {
        return;
    };
    match key {
        "ArrowLeft" | "ArrowRight" => {
            let steps = if key == "ArrowLeft" { -1 } else { 1 };
            app.act(app.timeline, move |state, _| state.step(bounds, steps));
        }
        "Home" | "End" => {
            let end = key == "End";
            app.act(app.timeline, move |state, _| state.to_edge(bounds, end));
        }
        "PageUp" | "PageDown" => {
            let later = key == "PageDown";
            app.act(app.timeline, move |state, _| {
                state.jump(&plot, bounds, later)
            });
        }
        "+" | "=" => app.act(app.timeline, move |state, _| state.zoom_in(bounds)),
        "-" => app.act(app.timeline, move |state, _| state.zoom_out(bounds)),
        "0" => app.act(app.timeline, |state, _| state.fit()),
        "Escape" => app.act(app.timeline, move |state, _| state.pin(bounds, None)),
        _ => {}
    }
}

/// The readout over the chart: the instant read and its facts on one wrapping line, or how to
/// read one; Unpin while an instant is pinned.
fn readout(app: AppState, guide: Memo<Option<Guide>>) -> AnyElement {
    let phone = app.form == Form::Phone;
    let pinned = computed(move || app.timeline.with(|state| state.cursor.is_some()));
    let words = dynamic(move || {
        let line = guide.with(|guide| {
            guide.as_ref().map(|guide| {
                format!(
                    "{} · {}",
                    guide.reading.time,
                    guide.reading.lines.join(" · ")
                )
            })
        });
        let read = line.is_some();
        let prompt = if phone { PROMPT_PHONE } else { PROMPT };
        text(line.unwrap_or_else(|| prompt.to_owned()))
            .test_id("timeline-readout")
            .font_family(FONT_TEXT)
            .text_size(px(if phone { 12.5 } else { 12.0 }))
            .line_height(px(16.0))
            .tabular_nums()
            .flex_1()
            .min_w(px(0.0))
            .text_color(color(if read { Token::Ink } else { Token::Ink3 }))
            .into_element()
    });
    let unpin = dynamic(move || {
        pinned.get().then(|| {
            untracked(|| {
                button(
                    app,
                    "Unpin",
                    ButtonKind::Quiet,
                    "btn-guide-unpin",
                    move || {
                        app.act(app.timeline, |state, _| {
                            state.cursor = None;
                            Vec::new()
                        })
                    },
                )
            })
        })
    });
    view()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .min_h(px(32.0))
        .child(words)
        .child(unpin)
        .into_element()
}

/// The line and its time over the lanes, and on desktop the card beside it; none of them takes
/// the pointer, so the lanes under them keep their presses.
fn overlay(app: AppState, guide: Guide) -> AnyElement {
    let (width, height) = (guide.width, guide.height);
    let card = (app.form == Form::Desktop).then(|| card(&guide));
    view()
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .w(px(width))
        .h(px(height))
        .pointer_events(PointerEvents::None)
        .child(
            canvas(move || paint(&guide))
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .w(px(width))
                .h(px(height))
                .accessibility_elements_hidden(true),
        )
        .children(card)
        .into_element()
}

fn paint(guide: &Guide) -> Painter {
    let line = ink(Token::Focus);
    // A pinned instant's line is dashed, so it reads apart from the pointer's.
    let dash = [px(4.0), px(3.0)];
    let p = Painter::new()
        .stroke_color(line)
        .line_width(1.2)
        .line_dash(if guide.hovered { &[] } else { &dash })
        .begin_path()
        .move_to(guide.x, guide.top - 6.0)
        .line_to(guide.x, guide.height - FOOT)
        .stroke()
        .line_dash(&[]);
    // The time on a chip over the axis labels, kept on the canvas.
    let words = &guide.reading.time;
    let half = words.chars().count() as f32 * AXIS_ADVANCE / 2.0 + 4.0;
    let centre = guide.x.min(guide.width - half).max(half);
    p.fill_color(line)
        .begin_path()
        .round_rect(
            bounds(
                point(px(centre - half), px(1.0)),
                size(px(half * 2.0), px(17.0)),
            ),
            px(3.0),
        )
        .fill()
        .font(&mono_font(AXIS_SIZE))
        .fill_color(ink(Token::Surface))
        .text_align(CanvasTextAlign::Center)
        .fill_text(words, centre, 13.5)
}

/// The desktop's card: the time and what was happening, beside the line on the side with room,
/// level with the pointer or the read lane.
fn card(guide: &Guide) -> AnyElement {
    let right = guide.x + CARD_GAP;
    let left = if right + CARD <= guide.width {
        right
    } else {
        (guide.x - CARD_GAP - CARD).max(0.0)
    };
    let lines = guide.reading.lines.len() as f32;
    let tall = 26.0 + lines * 17.0;
    let top = guide.y.min(guide.height - tall).max(0.0);
    view()
        .test_id("timeline-annotation")
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(px(CARD))
        .px(px(10.0))
        .py(px(7.0))
        .gap(px(2.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(color(Token::Rule2))
        .bg(color(Token::Surface))
        .child(
            text(guide.reading.time.clone())
                .font_family(FONT_TEXT)
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color(Token::Ink)),
        )
        .children(guide.reading.lines.iter().map(|line| {
            text(line.clone())
                .font_family(FONT_TEXT)
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(color(Token::Ink2))
        }))
        .into_element()
}
