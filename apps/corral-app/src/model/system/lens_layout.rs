//! Places a lens for the canvas, computed from the lens alone; nothing is placed by hand. A
//! state lens goes through the map's layered layout (states ranked along their transitions,
//! rows ordered to reduce crossings), each transition's words set at its route's middle and
//! pushed clear of the cards and of each other; a transition from a state to itself loops on
//! the card's right. A sequence lens puts participants in columns as wide as their names and
//! far enough apart for the widest message between them, and each message on its own row in
//! file order, a note under its words. Text is measured by the caller's text engine.

use std::collections::BTreeMap;

use super::layered::{LEdge, layered};
use super::layout::{Font, Measure, Rect};
use super::lens::{Diagram, Element};
use corral_types::lenses::RecipeLayout;

#[derive(Debug, Clone, PartialEq)]
pub struct NodeBox {
    /// Index in `Diagram.nodes`.
    pub node: usize,
    pub rect: Rect,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Arrow {
    /// Index in `Diagram.edges`.
    pub edge: usize,
    /// The path, ending at the target.
    pub points: Vec<(f32, f32)>,
    /// The box of its words (and a guard's or note's line under them).
    pub label: Rect,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LensLayout {
    pub width: f32,
    pub height: f32,
    pub nodes: Vec<NodeBox>,
    pub arrows: Vec<Arrow>,
    /// A sequence's lifelines: x, from y, to y.
    pub lifelines: Vec<(f32, f32, f32)>,
    /// A flowchart's groups, by index in `Drawing.groups`, outer ones first.
    pub groups: Vec<(usize, Rect)>,
    /// A sequence's blocks, outer ones first.
    pub frames: Vec<Frame>,
    /// A sequence's notes: the box and its lines.
    pub notes: Vec<(Rect, Vec<String>)>,
    /// Whether links run left to right, so they leave and reach boxes sideways.
    pub across: bool,
}

/// A sequence's block: its box, its keyword and words, and each later part's top and words.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub rect: Rect,
    pub kind: String,
    pub label: String,
    pub parts: Vec<(f32, String)>,
}

pub(super) const PAD: f32 = 12.0;
pub const NODE_H: f32 = 34.0;
/// Each further line of a box's words.
pub const NODE_LINE: f32 = 16.0;
/// One line of an edge's words.
pub const LINE_H: f32 = 15.0;
const LABEL_PAD: f32 = 8.0;
pub(super) const LOOP: f32 = 26.0;

/// An edge's words: its label, then its guard or note.
pub fn label_lines(diagram: &Diagram, edge: usize) -> (String, Option<String>) {
    let Some(e) = diagram.edges.get(edge) else {
        return (String::new(), None);
    };
    let detail = e.detail.as_ref().map(|d| match diagram.kind {
        RecipeLayout::Graph => format!("[{d}]"),
        RecipeLayout::OrderedLanes => d.clone(),
    });
    let lead = match diagram.kind {
        RecipeLayout::OrderedLanes => format!("{}. {}", edge + 1, e.label),
        RecipeLayout::Graph => e.label.clone(),
    };
    let lead = match e.glyphs() {
        Some(glyphs) => format!("{glyphs} {lead}"),
        None => lead,
    };
    (lead, detail)
}

/// A state's or participant's words: its marks' glyphs, then its label.
pub fn node_words(e: &Element) -> String {
    match e.glyphs() {
        Some(glyphs) => format!("{glyphs} {}", e.label),
        None => e.label.clone(),
    }
}

pub(super) fn label_size(diagram: &Diagram, edge: usize, measure: Measure) -> (f32, f32) {
    let (lead, detail) = label_lines(diagram, edge);
    let lines = lead.lines().count().max(1) as f32;
    let w = widest(Font::Label, &lead, measure)
        .max(detail.as_deref().map_or(0.0, |d| measure(Font::Sub, d)));
    let h = LINE_H * (lines + if detail.is_some() { 1.0 } else { 0.0 });
    ((w + 2.0 * LABEL_PAD).ceil(), h + 4.0)
}

/// The widest of `words`' lines.
pub(super) fn widest(font: Font, words: &str, measure: Measure) -> f32 {
    words
        .lines()
        .map(|line| measure(font, line))
        .fold(0.0, f32::max)
}

pub fn layout(diagram: &Diagram, room: f32, measure: Measure) -> LensLayout {
    match diagram.kind {
        // A flowchart read from Mermaid has shapes, groups and a direction of its own.
        RecipeLayout::Graph if !diagram.drawing.shapes.is_empty() => {
            super::lens_compound::graph(diagram, room, measure)
        }
        RecipeLayout::Graph => state(diagram, room, measure),
        RecipeLayout::OrderedLanes => super::lens_sequence::sequence(diagram, room, measure),
    }
}

pub(super) fn node_width(label: &str, measure: Measure) -> f32 {
    (widest(Font::Name, label, measure) + 32.0).max(84.0).ceil()
}

/// A box's height for its lines of words.
pub(super) fn node_height(label: &str) -> f32 {
    NODE_H + NODE_LINE * (label.lines().count().max(1) - 1) as f32
}

fn state(diagram: &Diagram, room: f32, measure: Measure) -> LensLayout {
    let sizes: Vec<(f32, f32)> = diagram
        .nodes
        .iter()
        .map(|n| {
            let words = node_words(n);
            (node_width(&words, measure), node_height(&words))
        })
        .collect();
    let edges: Vec<LEdge> = diagram
        .edges
        .iter()
        .enumerate()
        .filter_map(|(index, e)| {
            let (a, b) = e.ends?;
            Some(LEdge {
                index,
                a,
                b,
                pri: 1.0,
            })
        })
        .collect();
    let none = vec![false; sizes.len()];
    let g = layered(
        &sizes,
        &edges,
        &none,
        &none,
        (room - 2.0 * PAD).max(320.0),
        (false, false),
        None,
    );
    let mut out = LensLayout::default();
    for (node, rect) in g.pos.iter().enumerate() {
        out.nodes.push(NodeBox {
            node,
            rect: Rect {
                x: rect.x + PAD,
                y: rect.y + PAD,
                ..*rect
            },
        });
    }
    let mut width = g.width + 2.0 * PAD;
    let mut height = g.height + 2.0 * PAD;
    let mut taken: Vec<Rect> = out.nodes.iter().map(|n| n.rect).collect();
    // Transitions between the same two states (either way) share a route, and repeats on one
    // state share a loop: each takes its own lane so no stroke or mark hides another.
    let mut lanes: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut pairs: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for (a, b) in diagram.edges.iter().filter_map(|e| e.ends) {
        *pairs.entry((a.min(b), a.max(b))).or_default() += 1;
    }
    // Routes arrive by edge index; one from a state to itself has none.
    for (edge, e) in diagram.edges.iter().enumerate() {
        let Some((a, b)) = e.ends else { continue };
        let (w, h) = label_size(diagram, edge, measure);
        let lane = lanes.entry((a.min(b), a.max(b))).or_default();
        let k = *lane;
        *lane += 1;
        let (points, at) = if a == b {
            let Some(r) = out.nodes.get(a).map(|n| n.rect) else {
                continue;
            };
            let (x, cy) = (r.x + r.w, r.y + r.h / 2.0);
            let reach = LOOP + 14.0 * k as f32;
            let rise = 16.0 + 4.0 * k as f32;
            let points = vec![
                (x, cy - 8.0),
                (x + reach, cy - rise),
                (x + reach, cy + rise),
                (x, cy + 8.0),
            ];
            (points, (x + reach + 6.0 + w / 2.0, cy))
        } else {
            let Some((_, points)) = g.routes.iter().find(|(i, _)| *i == edge) else {
                continue;
            };
            let points: Vec<(f32, f32)> = points.iter().map(|(x, y)| (x + PAD, y + PAD)).collect();
            let boxes: Vec<Rect> = [a, b]
                .iter()
                .filter_map(|n| out.nodes.get(*n).map(|n| n.rect))
                .collect();
            let count = pairs.get(&(a.min(b), a.max(b))).copied().unwrap_or(1);
            let points = in_lane(&points, k, count, &boxes);
            let at = middle(&points);
            (points, at)
        };
        let label = clear(
            Rect {
                x: at.0 - w / 2.0,
                y: at.1 - h / 2.0,
                w,
                h,
            },
            &taken,
        );
        taken.push(label);
        width = width.max(label.x + label.w + PAD);
        height = height.max(label.y + label.h + PAD);
        out.arrows.push(Arrow {
            edge,
            points,
            label,
        });
    }
    // A lane can bend left of the first state; the drawing moves right rather than clip it.
    let left = out
        .arrows
        .iter()
        .flat_map(|a| a.points.iter().map(|p| p.0).chain([a.label.x]))
        .fold(PAD, f32::min);
    if left < PAD {
        let by = PAD - left;
        for n in &mut out.nodes {
            n.rect.x += by;
        }
        for a in &mut out.arrows {
            a.label.x += by;
            for p in &mut a.points {
                p.0 += by;
            }
        }
        width += by;
    }
    // Repeated loops on a state grow up and down; one on the first row moves the drawing down.
    let top = out
        .arrows
        .iter()
        .flat_map(|a| a.points.iter().map(|p| p.1).chain([a.label.y]))
        .fold(PAD, f32::min);
    if top < PAD {
        let by = PAD - top;
        for n in &mut out.nodes {
            n.rect.y += by;
        }
        for a in &mut out.arrows {
            a.label.y += by;
            for p in &mut a.points {
                p.1 += by;
            }
        }
        height += by;
    }
    let (right, bottom) = out
        .arrows
        .iter()
        .flat_map(|a| a.points.iter().copied())
        .fold((0.0_f32, 0.0_f32), |(x, y), p| (x.max(p.0), y.max(p.1)));
    width = width.max(right + PAD);
    height = height.max(bottom + PAD);
    out.width = width.ceil();
    out.height = height.ceil();
    out
}

/// The sideways shift of the k-th transition between one pair of states: none, then
/// alternately right and left in widening steps.
fn lane_offset(k: usize) -> f32 {
    let step = 14.0 * k.div_ceil(2) as f32;
    if k % 2 == 1 { step } else { -step }
}

/// Room kept between a lane's end and its state's rounded edge.
const END_INSET: f32 = 10.0;

/// A route moved into lane `k` of `count` between the same two states: its ends stay on the
/// states, spread across their width (never past it), and only its bends go out to the lane,
/// so every transition is drawn apart and still leaves and reaches its states. A route with no
/// bend gets two, a third and two thirds of the way down.
pub(super) fn in_lane(
    points: &[(f32, f32)],
    k: usize,
    count: usize,
    boxes: &[Rect],
) -> Vec<(f32, f32)> {
    let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
        return points.to_vec();
    };
    if count <= 1 {
        return points.to_vec();
    }
    let dx = lane_offset(k);
    let widest = (0..count).map(|i| lane_offset(i).abs()).fold(0.0, f32::max);
    let narrowest = boxes.iter().map(|r| r.w).fold(f32::MAX, f32::min);
    let room = (narrowest / 2.0 - END_INSET).max(0.0);
    let end_dx = if widest > 0.0 {
        dx * (room / widest).min(1.0)
    } else {
        0.0
    };
    // An end belongs to the state whose edge it sits on: the nearest by height.
    let attach = |(x, y): (f32, f32)| {
        let Some(r) = boxes.iter().min_by(|p, q| {
            let d = |r: &&Rect| (y - (r.y + r.h / 2.0)).abs();
            d(p).total_cmp(&d(q))
        }) else {
            return (x, y);
        };
        let lo = r.x + END_INSET;
        let hi = (r.x + r.w - END_INSET).max(lo);
        ((x + end_dx).clamp(lo, hi), y)
    };
    let mut bends: Vec<(f32, f32)> = points[1..points.len() - 1]
        .iter()
        .map(|&(x, y)| (x + dx, y))
        .collect();
    if bends.is_empty() {
        let at = |t: f32| {
            (
                first.0 + (last.0 - first.0) * t + dx,
                first.1 + (last.1 - first.1) * t,
            )
        };
        bends = vec![at(1.0 / 3.0), at(2.0 / 3.0)];
    }
    let mut out = vec![attach(first)];
    out.extend(bends);
    out.push(attach(last));
    out
}

/// The middle of a path: halfway along its middle segment.
pub(super) fn middle(points: &[(f32, f32)]) -> (f32, f32) {
    match points.len() {
        0 => (0.0, 0.0),
        1 => points[0],
        n => {
            let i = (n - 1) / 2;
            let (a, b) = (points[i], points[i + 1]);
            ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)
        }
    }
}

/// The nearest place for `label` that overlaps nothing taken: tried right, left, down and up
/// in growing steps.
pub(super) fn clear(label: Rect, taken: &[Rect]) -> Rect {
    let free = |r: &Rect| r.x >= 0.0 && r.y >= 0.0 && !taken.iter().any(|t| t.overlaps(r));
    if free(&label) {
        return label;
    }
    for step in 1..40 {
        let d = step as f32 * 8.0;
        for (dx, dy) in [(d, 0.0), (-d, 0.0), (0.0, d), (0.0, -d)] {
            let r = Rect {
                x: label.x + dx,
                y: label.y + dy,
                ..label
            };
            if free(&r) {
                return r;
            }
        }
    }
    label
}
