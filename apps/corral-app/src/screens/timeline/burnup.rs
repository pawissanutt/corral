//! Goal burn-up chart (`timeline::burnup`): scope vs. landed progress over the workspace period,
//! shaded gap area, completion summary pill, and terminal endpoints.

use std::f32::consts::TAU;

use nsh_core::canvas::CanvasTextAlign;
use nsh_core::prelude::*;

use crate::model::timeline::{self, Burnup, BurnupSeries, Point};
use crate::model::{Form, Hue};
use crate::state::AppState;
use crate::ui::chart::{grid, ink, mono_font, now};
use crate::ui::kit::marks::hue_ink;
use crate::ui::tokens::{FONT_MONO, FONT_TEXT, RADIUS_MD, TYPE_META, TYPE_MICRO, Token, color};

/// The burn-up's height (desktop 156 pt, phone 140 pt).
const BURNUP_HEIGHT: f32 = 156.0;
const BURNUP_HEIGHT_PHONE: f32 = 140.0;

/// The goal burn-up: round grid, scope dashed in `Ink3`, landed solid in `Ok` with translucent
/// area wash and shaded scope gap, wrapped in an elevated card on Desktop.
pub(super) fn burnup(app: AppState, series: BurnupSeries) -> AnyElement {
    let desktop = app.form == Form::Desktop;
    let height = if app.form == Form::Phone {
        BURNUP_HEIGHT_PHONE
    } else {
        BURNUP_HEIGHT
    };
    let latest = series.points.last().copied();
    let badge = desktop
        .then_some(latest)
        .flatten()
        .filter(|&(_, scope, _)| scope > 0)
        .map(|(_, scope, landed)| {
            let pct = ((landed as f32 / scope as f32) * 100.0).round() as u32;
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    text("Completion")
                        .font_family(FONT_TEXT)
                        .text_size(px(TYPE_MICRO))
                        .text_color(color(Token::Ink3)),
                )
                .child(
                    text(format!("{landed} / {scope} ({pct}%)"))
                        .font_family(FONT_MONO)
                        .tabular_nums()
                        .text_size(px(TYPE_META))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hue_ink(Hue::Ok)),
                )
                .into_element()
        });
    let width = signal(0.0_f32);
    let plot = view()
        .w_full()
        .on_layout(move |frame: &Bounds<Points>| width.set(frame.size.width.0))
        .child(dynamic(move || {
            let room = width.get();
            (room > 0.0).then(|| {
                let chart = timeline::burnup(&series, room, height);
                let spoken = chart.accessible_label.clone();
                canvas(move || paint_burnup(&chart))
                    .w(px(room))
                    .h(px(height))
                    .role(AccessibilityRole::Image)
                    .label(spoken)
                    .into_element()
            })
        }));
    let body = view().gap(px(6.0)).children(badge).child(plot);
    if desktop {
        body.mt(px(6.0))
            .p(px(12.0))
            .rounded(px(RADIUS_MD))
            .bg(color(Token::Surface))
            .border_1()
            .border_color(color(Token::Rule))
            .into_element()
    } else {
        body.mt(px(6.0)).into_element()
    }
}

fn polyline(p: Painter, points: &[Point]) -> Painter {
    points
        .iter()
        .enumerate()
        .fold(p.begin_path(), |p, (i, at)| {
            if i == 0 {
                p.move_to(at.x, at.y)
            } else {
                p.line_to(at.x, at.y)
            }
        })
        .stroke()
}

fn fill_under(mut p: Painter, points: &[Point], base_y: f32, fill: Hsla) -> Painter {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return p;
    };
    if points.len() < 2 {
        return p;
    }
    p = p.fill_color(fill).begin_path().move_to(first.x, base_y);
    for at in points {
        p = p.line_to(at.x, at.y);
    }
    p.line_to(last.x, base_y).close_path().fill()
}

fn fill_between(mut p: Painter, upper: &[Point], lower: &[Point], fill: Hsla) -> Painter {
    if upper.len() < 2 || lower.len() < 2 {
        return p;
    }
    let Some(first) = upper.first() else {
        return p;
    };
    p = p.fill_color(fill).begin_path().move_to(first.x, first.y);
    for at in &upper[1..] {
        p = p.line_to(at.x, at.y);
    }
    for at in lower.iter().rev() {
        p = p.line_to(at.x, at.y);
    }
    p.close_path().fill()
}

fn paint_burnup(chart: &Burnup) -> Painter {
    let axis = mono_font(10.5);
    let quiet = ink(Token::Ink3);
    let landed_hue = now(hue_ink(Hue::Ok));
    let [first_day, last_day] = &chart.axis_labels;
    let left = first_day.1;
    let right = last_day.1;
    let lines: Vec<(String, f32)> = chart
        .grid
        .iter()
        .map(|&(value, y)| (value.to_string(), y))
        .collect();
    let base_y = lines.first().map_or(chart.size.1 - 22.0, |&(_, y)| y);
    let mut p = grid(Painter::new(), left, right, &lines);
    p = fill_between(
        p,
        &chart.scope,
        &chart.landed,
        ink(Token::Rule2).opacity(0.20),
    );
    p = fill_under(p, &chart.landed, base_y, landed_hue.opacity(0.14));
    p = p
        .stroke_color(quiet)
        .line_width(1.5)
        .line_dash(&[px(4.0), px(3.0)]);
    p = polyline(p, &chart.scope);
    p = p.line_dash(&[]).stroke_color(landed_hue).line_width(2.2);
    p = polyline(p, &chart.landed);
    if let Some(last) = chart.scope.last() {
        p = p
            .fill_color(quiet)
            .begin_path()
            .arc(last.x, last.y, 2.8, 0.0, TAU)
            .fill();
    }
    if let Some(last) = chart.landed.last() {
        p = p
            .fill_color(landed_hue)
            .begin_path()
            .arc(last.x, last.y, 3.2, 0.0, TAU)
            .fill();
    }
    p = p
        .font(&axis)
        .fill_color(quiet)
        .text_align(CanvasTextAlign::End);
    for (words, x, y) in &chart.series_labels {
        p = p.fill_text(words, *x, *y);
    }
    p.text_align(CanvasTextAlign::Start)
        .fill_text(&first_day.0, first_day.1, first_day.2)
        .text_align(CanvasTextAlign::End)
        .fill_text(&last_day.0, last_day.1, last_day.2)
}
