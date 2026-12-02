//! The time guide over the lanes chart, on desktop, web and phone: a vertical line across every
//! lane at the instant read, the instant's time at its head and, on desktop, a card beside it
//! saying what the lane under the pointer was doing then (`model::timeline::read`). The mouse
//! reads the instant it points at (a recorded instant only on its mark, snapping to it), and
//! leaving the chart, scrolling or reflowing it drops that reading; a click pins it, a key or
//! zoom acts on it, and a finger's tap on a lane on any form, or the keys once the chart has the focus (← → step, Page Up / Page Down to the
//! previous or next recorded change, Home / End, + − zoom, 0 fit, Escape unpin), pin an instant
//! that stays until unpinned, read on the selected lane. The readout line over the chart says
//! the same in words on every form. Positions are the chart's own: the guide maps them through
//! the layout drawn, so zoom, filters, scrolling and resizing move it with the lanes. Test ids
//! "timeline-plot", "timeline-readout", "timeline-annotation", "btn-guide-unpin".

use std::cell::Cell;
use std::rc::Rc;

use nsh_core::TouchEvent;
use nsh_core::canvas::CanvasTextAlign;
use nsh_core::keymap::Keystroke;
use nsh_core::prelude::*;

use super::chart::{BAR, DOT, bar_top};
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
/// Horizontal pointer travel before a click becomes a timeline pan drag.
const DRAG_THRESHOLD: f32 = 5.0;
/// Points per discrete mouse wheel notch line.
const WHEEL_LINE: f32 = 36.0;
/// Vertical wheel travel in points for a 2x zoom step.
const WHEEL_ZOOM_SPAN: f64 = 360.0;
/// What the readout says while nothing is read.
const PROMPT: &str = "Point to read, click to pin, scroll to zoom, drag to pan — or focus: ← → \
                      step, Page Up / Page Down jump, + − zoom, 0 fits, Escape unpins.";
const PROMPT_PHONE: &str = "Tap a lane to read that instant.";

/// Active horizontal drag snapshot so frame deltas compute from the drag origin.
#[derive(Clone, Copy)]
struct Drag {
    bounds: (i64, i64),
    origin: (i64, i64),
    plot_width: f32,
    start_x: f32,
    last_delta: i64,
}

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

/// Whether the latest input over the chart was a finger (a tap then reads without opening),
/// and how often a click on a lane asked to give the plot the keys.
pub(super) type Input = (Signal<bool>, Signal<u32>);

/// What the frame reads: the page's content, the layout drawn, how often the page scrolled and
/// the chart's input.
pub(super) type Sources = (Memo<Shown>, Memo<Option<Rc<Layout>>>, Signal<u32>, Input);

/// Drops the pointer's reading whenever `moved` reads a new value after its first: the plot
/// moved under a pointer that stayed put, so its last place there no longer shows that instant.
fn drop_when<T: PartialEq + 'static>(
    hover: Signal<Option<(f32, f32)>>,
    moved: impl Fn() -> T + 'static,
) {
    let seen = std::cell::RefCell::new(None::<T>);
    effect(move || {
        let now = moved();
        let before = seen.replace(Some(now));
        if before.is_some() && before != *seen.borrow() {
            untracked(|| hover.set(None));
        }
    });
}

/// The chart (`chart`, laid out as `laid`) inside the frame that reads the pointer, touches and
/// keys, with the readout line over it and the guide over the lanes.
pub(super) fn frame(
    app: AppState,
    (data, laid, scrolled, (touch, asked)): Sources,
    chart: AnyElement,
) -> AnyElement {
    let hover: Signal<Option<(f32, f32)>> = signal(None);
    // Scrolling and reflow (a resize, the sidebar folding) move the plot under the pointer.
    // So does whatever redraws the lanes or the controls over them at the same width (filters,
    // zoom, a selection, the clock's minute): the reading goes until the pointer moves again.
    drop_when(hover, move || scrolled.get());
    drop_when(hover, move || laid.get());
    drop_when(hover, move || {
        app.timeline
            .with(|state| (state.search.clone(), state.phases.clone(), state.zoom))
    });
    let guide = computed(move || read_guide(app, data, laid.get()?, hover.get()));
    // Pins what the pointer reads, so the key or control acting next keeps it in view.
    let hold = move || {
        let held = untracked(|| {
            guide.with(|guide| {
                let guide = guide.as_ref().filter(|guide| guide.hovered)?;
                Some((guide.reading.at, guide.reading.lane.clone()))
            })
        });
        let bounds = untracked(|| data.with(|shown| Some(shown.lens.as_ref()?.bounds)));
        if let (Some((at, lane)), Some(bounds)) = (held, bounds) {
            app.act(app.timeline, move |state, _| state.pin_on(bounds, at, lane));
        }
    };
    let keys = [
        "left", "right", "home", "end", "pageup", "pagedown", "plus", "shift+=", "minus", "0",
    ]
    .into_iter()
    .filter_map(|key| Keystroke::parse_with(key, false).ok());
    let handle = element_ref();
    let drag: Rc<Cell<Option<Drag>>> = Rc::new(Cell::new(None));
    let dragging: Signal<bool> = signal(false);
    let zoomed = computed(move || data.with(|shown| shown.lens.as_ref().is_some_and(|l| l.zoomed)));
    let drag_grant = drag.clone();
    let drag_move = drag.clone();
    let drag_end = drag.clone();
    let drag_cancel = drag;
    let handle_grant = handle;
    // A lane's box is drawn anew by the press it takes, so the plot, which stays, takes the
    // keys for it.
    let first = std::cell::Cell::new(true);
    effect(move || {
        asked.get();
        if !first.replace(false) {
            handle.focus();
        }
    });
    let plot = view()
        .element_ref(&handle)
        .test_id("timeline-plot")
        .relative()
        .w_full()
        .rounded(px(4.0))
        .when(app.form == Form::Desktop, |v| {
            v.style_when(zoomed, |s| s.cursor(Cursor::Grab))
                .style_when(dragging, |s| s.cursor(Cursor::Grabbing))
        })
        .on_mouse_move(move |event: &MouseEvent| {
            // A browser's mouse events after a tap say where the finger was, not a hover.
            if event.pointer_type == PointerType::Touch || dragging.get_untracked() {
                return;
            }
            if touch.get_untracked() {
                touch.set(false);
            }
            let at = (event.position.x.0, event.position.y.0);
            if hover.get_untracked() != Some(at) {
                hover.set(Some(at));
            }
        })
        .on_mouse_leave(move |_: &MouseEvent| hover.set(None))
        // Mouse wheel zooms around the pointer horizontally-anchored; horizontal wheel or
        // Shift+wheel pans earlier/later. Using move-only TouchClaim keeps vertical wheel
        // events delivered here instead of bypassing to the page scroller.
        .on_wheel(move |event: &WheelEvent| wheel(app, (data, laid), event))
        .on_pinch(move |event: &PinchEvent| pinch(app, (data, laid), event))
        .claim_touches(TouchClaim::on_move().capture().ask(move |req: &ClaimRequest| {
            let zoomed = untracked(|| data.with(|shown| shown.lens.as_ref().is_some_and(|l| l.zoomed)));
            let dx = req.event.gesture.delta.x.0.abs();
            let dy = req.event.gesture.delta.y.0.abs();
            if zoomed && dx >= DRAG_THRESHOLD && dx > dy {
                req.claim();
            }
        }))
        .keep_touches(true)
        .on_responder_grant(move |e: &ResponderEvent| {
            handle_grant.cancel_press();
            hover.set(None);
            dragging.set(true);
            let snapshot = untracked(|| {
                let (bounds, origin) =
                    data.with(|shown| shown.lens.as_ref().map(|l| (l.bounds, l.visible)))?;
                let layout = laid.get()?;
                (origin != bounds).then_some(Drag {
                    bounds,
                    origin,
                    plot_width: layout.plot_width.max(1.0),
                    start_x: e.page.x.0,
                    last_delta: 0,
                })
            });
            drag_grant.set(snapshot);
        })
        .on_responder_move(move |e: &ResponderEvent| {
            if let Some(mut state) = drag_move.get() {
                let dx = e.page.x.0 - state.start_x;
                let span = (state.origin.1 - state.origin.0).max(1) as f32;
                let delta = -((dx / state.plot_width) * span).round() as i64;
                if delta != state.last_delta {
                    state.last_delta = delta;
                    drag_move.set(Some(state));
                    app.act(app.timeline, move |s, _| {
                        s.pan_from(state.bounds, state.origin, delta)
                    });
                }
            }
        })
        .on_responder_release(move |_: &ResponderEvent| {
            drag_end.set(None);
            dragging.set(false);
        })
        .on_responder_terminate(move |_: &ResponderEvent| {
            drag_cancel.set(None);
            dragging.set(false);
        })
        // A mouse's presses come as touches too: only a finger's count.
        .on_touch(move |event: &TouchEvent| {
            let finger = event
                .points
                .iter()
                .any(|point| point.pointer_type == PointerType::Touch);
            if touch.get_untracked() != finger {
                touch.set(finger);
            }
        })
        // A click on the plot pins the instant pointed at, for the zoom controls to keep, and
        // gives the plot the keys.
        .on_press(move |event: &PressEvent| {
            press(app, (data, laid), event, touch.get_untracked());
            handle.focus();
        })
        .focusable(true)
        .focus_visible(|s| {
            s.outline(px(2.0))
                .outline_color(color(Token::Focus))
                .outline_offset(px(2.0))
        })
        .capture_keys(KeyCapture::keys(keys))
        .on_key_down(move |event: &KeyEvent| {
            // A key acts on the instant inspected: the pointer's, pinned first, else the pin.
            hold();
            if hover.get_untracked().is_some() {
                hover.set(None);
            }
            key(app, data, event.key.as_ref());
        })
        .role(AccessibilityRole::Group)
        .label("Lanes chart. Left and right read an instant; scroll or plus and minus zoom; drag pans.")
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

/// Mouse-wheel interaction over the lanes plot: vertical wheels zoom around the cursor;
/// horizontal wheels (or Shift + vertical wheel) pan earlier/later.
fn wheel(app: AppState, (data, laid): (Memo<Shown>, Memo<Option<Rc<Layout>>>), event: &WheelEvent) {
    let (Some(bounds), Some(layout)) = untracked(|| {
        (
            data.with(|shown| shown.lens.as_ref().map(|lens| lens.bounds)),
            laid.get(),
        )
    }) else {
        return;
    };
    let pts = event.delta.points(px(WHEEL_LINE));
    let (dx, dy) = (pts.x.0, pts.y.0);
    if dx.abs() < f32::EPSILON && dy.abs() < f32::EPSILON {
        return;
    }
    if event.modifiers.shift || dx.abs() > dy.abs() {
        let raw = if dx.abs() >= dy.abs() { dx } else { dy };
        let span = (layout.end - layout.start).max(1) as f64;
        let width = f64::from(layout.plot_width.max(1.0));
        let mut delta = ((f64::from(raw) / width) * span).round() as i64;
        if delta == 0 && raw.abs() >= 1.0 {
            delta = if raw > 0.0 { 1 } else { -1 };
        }
        app.act(app.timeline, move |state, _| state.pan_by(bounds, delta));
    } else {
        let factor = 2.0_f64.powf((f64::from(dy) / WHEEL_ZOOM_SPAN).clamp(-1.3, 1.3));
        let anchor = layout
            .minute_at(event.position.x.0)
            .unwrap_or((layout.start + layout.end) / 2);
        app.act(app.timeline, move |state, _| {
            state.zoom_around(bounds, anchor, factor)
        });
    }
}

/// Touchpad pinch zoom anchored at the pointer's time on the plot.
fn pinch(app: AppState, (data, laid): (Memo<Shown>, Memo<Option<Rc<Layout>>>), event: &PinchEvent) {
    let (Some(bounds), Some(layout)) = untracked(|| {
        (
            data.with(|shown| shown.lens.as_ref().map(|lens| lens.bounds)),
            laid.get(),
        )
    }) else {
        return;
    };
    let scale = (1.0 + f64::from(event.delta.0)).clamp(0.4, 2.5);
    if (scale - 1.0).abs() > 1e-4 {
        let factor = 1.0 / scale;
        let anchor = layout
            .minute_at(event.position.x.0)
            .unwrap_or((layout.start + layout.end) / 2);
        app.act(app.timeline, move |state, _| {
            state.zoom_around(bounds, anchor, factor)
        });
    }
}

/// Where the pointer at (`x`, `y`) reads: the minute under it on the lane under it, or a
/// recorded instant's own minute while it is on that instant's mark (never off it).
fn pointed(layout: &Layout, phone: bool, (x, y): (f32, f32)) -> Option<(i64, Option<String>)> {
    let at = layout.minute_at(x)?;
    let Some(lane) = layout.lane_at(y) else {
        return Some((at, None));
    };
    let top = bar_top(layout, phone, lane.y, BAR);
    let mark = lane
        .segments
        .iter()
        .filter_map(|s| Some((s.instant?, (s.x + s.width / 2.0 - x).abs())))
        .filter(|&(_, off)| off <= DOT / 2.0 && (top..=top + BAR).contains(&y))
        .min_by(|a, b| a.1.total_cmp(&b.1));
    Some((mark.map_or(at, |(at, _)| at), Some(lane.id.clone())))
}

/// A press on the plot outside a lane's boxes, read where it lands (the keyboard's has no place
/// and pins nothing): it pins that instant on the lane there, and a finger's also selects it
/// without opening it, so a tap reads a gap as it reads a span.
fn press(
    app: AppState,
    (data, laid): (Memo<Shown>, Memo<Option<Rc<Layout>>>),
    event: &PressEvent,
    touch: bool,
) {
    let phone = app.form == Form::Phone;
    let at = (event.position.x.0, event.position.y.0);
    let read = untracked(|| laid.get())
        .filter(|_| event.clicks > 0)
        .and_then(|layout| pointed(&layout, phone, at));
    let bounds = untracked(|| data.with(|shown| Some(shown.lens.as_ref()?.bounds)));
    let (Some((at, lane)), Some(bounds)) = (read, bounds) else {
        return;
    };
    app.act(app.timeline, move |state, _| {
        if (touch || phone) && lane.is_some() {
            state.selected.clone_from(&lane);
        }
        state.pin_on(bounds, at, lane)
    });
}

/// What the guide reads: the pointer's instant on the lane under it, else the pinned instant
/// on the lane it was pinned on or the selected one, while it is inside the interval drawn.
fn read_guide(
    app: AppState,
    data: Memo<Shown>,
    layout: Rc<Layout>,
    hover: Option<(f32, f32)>,
) -> Option<Guide> {
    let phone = app.form == Form::Phone;
    let read = hover.and_then(|(x, y)| {
        let (at, lane) = pointed(&layout, phone, (x, y))?;
        Some((at, lane, Some(y)))
    });
    let hovered = read.is_some();
    let (at, lane, y) = match read {
        Some(read) => read,
        None => {
            let (cursor, lane) = app.timeline.with(|state| {
                let lane = state.cursor_lane.clone().or(state.selected.clone());
                (state.cursor, lane)
            });
            let at = cursor.filter(|at| (layout.start..=layout.end).contains(at))?;
            let lane = lane.filter(|id| layout.lanes.iter().any(|lane| lane.id == *id));
            (at, lane, None)
        }
    };
    let reading = data.with(|shown| {
        let (plot, window) = (shown.filtered.as_ref()?, shown.window.as_ref()?);
        Some(
            app.feed
                .with(|feed| timeline::read(plot, (at, lane.as_deref()), window, feed)),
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
            // Two lines at most where a pointer reads, so the readout never moves the plot
            // under it.
            .when(!phone, |words| words.number_of_lines(2u32))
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
        .when(phone, |row| row.min_h(px(32.0)))
        .when(!phone, |row| row.h(px(32.0)))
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
