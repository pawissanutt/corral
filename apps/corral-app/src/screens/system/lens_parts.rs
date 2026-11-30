//! What a diagram read from Mermaid adds to the lens canvas: group frames with their captions,
//! a sequence's block boxes with their parts and its notes, boxes in their shapes and looks, and
//! links in their lines with a head at either end. Colours a diagram names are used only as
//! fills, strokes and text; a fill without a text colour gets dark or light text by its
//! lightness, so its words stay readable in either appearance.

use nsh_core::canvas::CanvasTextAlign;
use nsh_core::prelude::*;

use super::canvas::{bounds, css, ink};
use crate::model::system::layout::{Font, Rect};
use crate::model::system::lens::Diagram;
use crate::model::system::lens_drawing::{Line, Link, Look, Rgb, Shape};
use crate::model::system::lens_layout::{LINE_H, LensLayout, NODE_LINE};
use crate::ui::tokens::Token;

pub(super) fn hex(rgb: Rgb) -> Hsla {
    let [r, g, b] = rgb;
    Hsla::from(nsh_core::prelude::rgb(
        (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b),
    ))
}

/// Readable text on `fill`: the diagram's own colour, else dark on a light fill, light on a
/// dark one.
fn text_on(look: Look, plain: Hsla) -> Hsla {
    match (look.text, look.fill) {
        (Some(text), _) => hex(text),
        (None, Some([r, g, b])) => {
            let light = 0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b);
            hex(if light > 150.0 {
                [17, 17, 17]
            } else {
                [245, 245, 245]
            })
        }
        (None, None) => plain,
    }
}

const DASH: [f32; 2] = [5.0, 4.0];

fn dashed(p: Painter, on: bool) -> Painter {
    if on {
        p.line_dash(&[px(DASH[0]), px(DASH[1])])
    } else {
        p.line_dash(&[])
    }
}

/// Every group's frame, outer ones first, each a shade deeper than the one around it.
pub(super) fn groups(mut p: Painter, layout: &LensLayout, d: &Diagram) -> Painter {
    for (g, r) in &layout.groups {
        let Some(group) = d.drawing.groups.get(*g) else {
            continue;
        };
        let look = group.look;
        let fill = look.fill.map_or(ink(Token::BgSunk), hex);
        p = p
            .global_alpha(if look.fill.is_some() { 0.35 } else { 0.7 })
            .fill_color(fill)
            .begin_path()
            .round_rect(bounds(*r), px(8.0))
            .fill()
            .global_alpha(1.0);
        p = dashed(p, look.dashed)
            .stroke_color(look.stroke.map_or(ink(Token::Rule2), hex))
            .line_width(1.0)
            .stroke()
            .line_dash(&[]);
        let caption = group.label.lines().collect::<Vec<_>>().join(" · ");
        p = p
            .font(&css(Font::Label))
            .fill_color(look.text.map_or(ink(Token::Ink2), hex))
            .text_align(CanvasTextAlign::Left)
            .fill_text(&caption, r.x + 10.0, r.y + 15.0);
    }
    p
}

/// A sequence's blocks: a box with its keyword in a tab and its words beside, each later part
/// under a dashed line with its words.
pub(super) fn frames(mut p: Painter, layout: &LensLayout) -> Painter {
    for f in &layout.frames {
        let r = f.rect;
        p = p
            .stroke_color(ink(Token::Ink3))
            .line_width(1.0)
            .begin_path()
            .rect(bounds(r))
            .stroke();
        let tab = super::canvas::measure(Font::Label, &f.kind) + 14.0;
        p = p
            .fill_color(ink(Token::Surface2))
            .begin_path()
            .rect(bounds(Rect {
                x: r.x,
                y: r.y,
                w: tab,
                h: LINE_H + 5.0,
            }))
            .fill()
            .stroke()
            .font(&css(Font::Label))
            .fill_color(ink(Token::Ink2))
            .text_align(CanvasTextAlign::Left)
            .fill_text(&f.kind, r.x + 7.0, r.y + 14.0);
        if !f.label.is_empty() {
            p = p
                .font(&css(Font::Sub))
                .fill_color(ink(Token::Ink2))
                .fill_text(&format!("[{}]", f.label), r.x + tab + 8.0, r.y + 14.0);
        }
        for (y, words) in &f.parts {
            p = dashed(p, true)
                .stroke_color(ink(Token::Ink3))
                .begin_path()
                .move_to(r.x, *y)
                .line_to(r.x + r.w, *y)
                .stroke()
                .line_dash(&[]);
            if !words.is_empty() {
                p = p
                    .font(&css(Font::Sub))
                    .fill_color(ink(Token::Ink2))
                    .text_align(CanvasTextAlign::Left)
                    .fill_text(&format!("[{words}]"), r.x + 8.0, y + 15.0);
            }
        }
    }
    p
}

/// A sequence's notes, over the lifelines they stand on.
pub(super) fn notes(mut p: Painter, layout: &LensLayout) -> Painter {
    for (r, lines) in &layout.notes {
        p = p
            .fill_color(ink(Token::Surface2))
            .begin_path()
            .round_rect(bounds(*r), px(4.0))
            .fill()
            .stroke_color(ink(Token::Rule2))
            .line_width(1.0)
            .stroke()
            .font(&css(Font::Sub))
            .fill_color(ink(Token::Ink))
            .text_align(CanvasTextAlign::Left);
        for (i, line) in lines.iter().enumerate() {
            p = p.fill_text(line, r.x + 8.0, r.y + 16.0 + LINE_H * i as f32);
        }
    }
    p
}

/// A box in its shape and look; `plain` is its ink without a look of its own.
pub(super) fn shaped(
    p: Painter,
    r: Rect,
    (shape, look): (Shape, Look),
    edge: Hsla,
    plain: Hsla,
    width: f32,
    words: &str,
) -> Painter {
    let fill = look.fill.map_or(ink(Token::Surface), hex);
    let stroke = look.stroke.map_or(edge, hex);
    let p = p.fill_color(fill).begin_path();
    let p = match shape {
        Shape::Pill => p.round_rect(bounds(r), px(r.h / 2.0)),
        Shape::Round => p.round_rect(bounds(r), px((r.h / 2.0).min(16.0))),
        Shape::Box | Shape::Cylinder => p.round_rect(bounds(r), px(5.0)),
        Shape::Diamond => {
            let cy = r.y + r.h / 2.0;
            p.move_to(r.x + 12.0, r.y)
                .line_to(r.x + r.w - 12.0, r.y)
                .line_to(r.x + r.w, cy)
                .line_to(r.x + r.w - 12.0, r.y + r.h)
                .line_to(r.x + 12.0, r.y + r.h)
                .line_to(r.x, cy)
                .close_path()
        }
    };
    let mut p = dashed(p.fill(), look.dashed)
        .stroke_color(stroke)
        .line_width(width)
        .stroke();
    if shape == Shape::Cylinder {
        // A store's lip.
        p = p
            .begin_path()
            .ellipse(
                point(px(r.x + r.w / 2.0), px(r.y + 5.0)),
                size(px(r.w / 2.0 - 2.0), px(4.0)),
                Radians(0.0),
                Radians(0.0),
                Radians(std::f32::consts::PI),
                false,
            )
            .stroke();
    }
    let p = p.line_dash(&[]);
    words_in(p, r, words, text_on(look, plain))
}

/// A box's lines of words, centred on it.
pub(super) fn words_in(mut p: Painter, r: Rect, words: &str, ink: Hsla) -> Painter {
    let lines: Vec<&str> = words.lines().collect();
    let first = r.y + r.h / 2.0 + 4.5 - NODE_LINE * (lines.len().max(1) - 1) as f32 / 2.0;
    p = p
        .font(&css(Font::Name))
        .fill_color(ink)
        .text_align(CanvasTextAlign::Center);
    for (i, line) in lines.iter().enumerate() {
        p = p.fill_text(line, r.x + r.w / 2.0, first + NODE_LINE * i as f32);
    }
    p
}

/// A link's line in its kind: solid, dashed or thick.
pub(super) fn line(p: Painter, link: Link, width: f32) -> Painter {
    let p = dashed(p, link.line == Line::Dashed);
    p.line_width(if link.line == Line::Thick {
        width + 1.4
    } else {
        width
    })
}

/// Points along a route, the end pulled back so the head does not sink into the box.
pub(super) fn trim(points: &[(f32, f32)], by: f32, across: bool) -> Vec<(f32, f32)> {
    let mut out = points.to_vec();
    let n = out.len();
    if n < 2 {
        return out;
    }
    let ((x0, y0), (x1, y1)) = (out[n - 2], out[n - 1]);
    let length = ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt().max(1.0);
    let k = by.min(length - 0.5);
    out[n - 1] = if (x1 - x0).abs() > 0.6 && (y1 - y0).abs() > 0.6 {
        if across {
            (x1 - (x1 - x0).signum() * k, y1)
        } else {
            (x1, y1 - (y1 - y0).signum() * k)
        }
    } else {
        (x1 - (x1 - x0) / length * k, y1 - (y1 - y0) / length * k)
    };
    out
}

/// Straight where a step is level or upright, else an S-curve along the flow: between rows
/// down, between columns across.
pub(super) fn curve(p: Painter, points: &[(f32, f32)], across: bool) -> Painter {
    let Some(&(x, y)) = points.first() else {
        return p;
    };
    let mut p = p.begin_path().move_to(x, y);
    for pair in points.windows(2) {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        p = if (x1 - x0).abs() < 0.6 || (y1 - y0).abs() < 0.6 {
            p.line_to(x1, y1)
        } else if across {
            let mx = (x0 + x1) / 2.0;
            p.bezier_curve_to(
                point(px(mx), px(y0)),
                point(px(mx), px(y1)),
                point(px(x1), px(y1)),
            )
        } else {
            let my = (y0 + y1) / 2.0;
            p.bezier_curve_to(
                point(px(x0), px(my)),
                point(px(x1), px(my)),
                point(px(x1), px(y1)),
            )
        };
    }
    p
}

/// A filled head at the route's end, along the curve's last direction.
pub(super) fn head(p: Painter, points: &[(f32, f32)], across: bool) -> Painter {
    let n = points.len();
    if n < 2 {
        return p;
    }
    let ((x0, y0), (x1, y1)) = (points[n - 2], points[n - 1]);
    let (ux, uy) = if (x1 - x0).abs() > 0.6 && (y1 - y0).abs() > 0.6 {
        if across {
            ((x1 - x0).signum(), 0.0)
        } else {
            (0.0, (y1 - y0).signum())
        }
    } else {
        let l = ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt().max(1.0);
        ((x1 - x0) / l, (y1 - y0) / l)
    };
    let (w, len) = (4.5, 8.0);
    let (bx, by) = (x1 - ux * len, y1 - uy * len);
    p.line_dash(&[])
        .begin_path()
        .move_to(x1, y1)
        .line_to(bx - uy * w, by + ux * w)
        .line_to(bx + uy * w, by - ux * w)
        .close_path()
        .fill()
}
