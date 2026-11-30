//! Places a sequence: participants in columns as wide as their names and far enough apart for
//! the widest message between them, then each step on its own row in file order: a message
//! (a note under its words), a block's head or next part, a note. A block's box holds its rows
//! and reaches past every participant they touch; an outer block reaches past the ones inside.

use super::layout::{Font, Measure, Rect};
use super::lens::Diagram;
use super::lens_drawing::{Side, Step};
use super::lens_layout::{
    Arrow, Frame, LINE_H, LOOP, LensLayout, NodeBox, PAD, label_size, node_height, node_width,
    node_words, widest,
};

const HEAD_GAP: f32 = 18.0;
const ROW: f32 = 30.0;
const COLUMN_GAP: f32 = 40.0;
/// A block's head or next part: one line of words and room around it.
const FRAME_HEAD: f32 = LINE_H + 14.0;
/// Room between a block's box and what it holds, per block inside it.
const FRAME_PAD: f32 = 14.0;
const FRAME_STEP: f32 = 8.0;
/// A note's widest line before its words wrap.
pub const NOTE_MAX: f32 = 340.0;
const NOTE_PAD: f32 = 8.0;

/// A block still open while its rows are placed.
struct Open {
    top: f32,
    kind: String,
    label: String,
    parts: Vec<(f32, String)>,
    lo: f32,
    hi: f32,
    /// Blocks nested inside it, at most.
    inner: usize,
}

pub fn sequence(diagram: &Diagram, _room: f32, measure: Measure) -> LensLayout {
    let n = diagram.nodes.len();
    let words: Vec<String> = diagram.nodes.iter().map(node_words).collect();
    let widths: Vec<f32> = words.iter().map(|w| node_width(w, measure)).collect();
    let head = words.iter().map(|w| node_height(w)).fold(0.0, f32::max);
    let steps: Vec<Step> = if diagram.drawing.steps.is_empty() {
        (0..diagram.edges.len()).map(Step::Message).collect()
    } else {
        diagram.drawing.steps.clone()
    };
    // Centres: each next column clears the boxes, then every message's words and every note
    // over two participants fit between its ends; the nearest spans first so a wide one widens
    // only the gap it crosses last.
    let mut centre = vec![0.0_f32; n];
    let mut x = PAD;
    for (i, w) in widths.iter().enumerate() {
        centre[i] = x + w / 2.0;
        x += w + COLUMN_GAP;
    }
    let notes: Vec<Vec<String>> = steps
        .iter()
        .map(|step| match step {
            Step::Note { text, .. } => wrap(text, measure),
            _ => Vec::new(),
        })
        .collect();
    let note_w = |lines: &[String]| {
        lines
            .iter()
            .map(|l| measure(Font::Sub, l))
            .fold(0.0, f32::max)
            + 2.0 * NOTE_PAD
    };
    let mut spans: Vec<(usize, usize, f32)> = Vec::new();
    for (step, lines) in steps.iter().zip(&notes) {
        match step {
            Step::Message(edge) => {
                if let Some((a, b)) = diagram.edges.get(*edge).and_then(|e| e.ends)
                    && a != b
                {
                    spans.push((
                        a.min(b),
                        a.max(b),
                        label_size(diagram, *edge, measure).0 + 16.0,
                    ));
                }
            }
            Step::Note { from, to, .. } if from != to => {
                spans.push((*from, *to, note_w(lines) - 40.0));
            }
            _ => {}
        }
    }
    spans.sort_by_key(|(a, b, _)| b - a);
    for (a, b, need) in spans {
        if b >= n {
            continue;
        }
        let short = need - (centre[b] - centre[a]);
        if short > 0.0 {
            for c in centre.iter_mut().skip(b) {
                *c += short;
            }
        }
    }
    let mut out = LensLayout::default();
    for (node, (c, w)) in centre.iter().zip(&widths).enumerate() {
        let rect = Rect {
            x: c - w / 2.0,
            y: PAD,
            w: *w,
            h: head,
        };
        out.nodes.push(NodeBox { node, rect });
    }
    let mut y = PAD + head + HEAD_GAP;
    let mut open: Vec<Open> = Vec::new();
    // Widen every open block to hold `lo..hi`.
    let reach = |open: &mut Vec<Open>, lo: f32, hi: f32| {
        for frame in open.iter_mut() {
            frame.lo = frame.lo.min(lo);
            frame.hi = frame.hi.max(hi);
        }
    };
    for (step, lines) in steps.iter().zip(&notes) {
        match step {
            Step::Message(edge) => {
                let Some((a, b)) = diagram.edges.get(*edge).and_then(|e| e.ends) else {
                    continue;
                };
                if a >= n || b >= n {
                    continue;
                }
                let (w, h) = label_size(diagram, *edge, measure);
                let top = y;
                let line = top + h + 2.0;
                let (points, label) = if a == b {
                    let x = centre[a];
                    y = line + 14.0 + ROW - 10.0;
                    (
                        vec![
                            (x, line),
                            (x + LOOP, line),
                            (x + LOOP, line + 14.0),
                            (x, line + 14.0),
                        ],
                        Rect {
                            x: x + 6.0,
                            y: top,
                            w,
                            h,
                        },
                    )
                } else {
                    let (x0, x1) = (centre[a], centre[b]);
                    y = line + ROW - 6.0;
                    (
                        vec![(x0, line), (x1, line)],
                        Rect {
                            x: (x0 + x1) / 2.0 - w / 2.0,
                            y: top,
                            w,
                            h,
                        },
                    )
                };
                let right = points.iter().map(|p| p.0).fold(label.x + label.w, f32::max);
                let left = points.iter().map(|p| p.0).fold(label.x, f32::min);
                reach(&mut open, left, right);
                out.arrows.push(Arrow {
                    edge: *edge,
                    points,
                    label,
                });
            }
            Step::Note { from, to, side, .. } => {
                let (Some(&a), Some(&b)) = (centre.get(*from), centre.get(*to)) else {
                    continue;
                };
                let w = note_w(lines).max(if from == to { 0.0 } else { b - a + 40.0 });
                let h = LINE_H * lines.len().max(1) as f32 + 2.0 * NOTE_PAD - 4.0;
                let x = match side {
                    Side::Over => (a + b) / 2.0 - w / 2.0,
                    Side::Right => a + 10.0,
                    Side::Left => a - 10.0 - w,
                };
                let rect = Rect { x, y, w, h };
                reach(&mut open, rect.x, rect.x + rect.w);
                out.notes.push((rect, lines.clone()));
                y += h + 12.0;
            }
            Step::Open { kind, label } => {
                open.push(Open {
                    top: y,
                    kind: kind.clone(),
                    label: label.clone(),
                    parts: Vec::new(),
                    lo: f32::INFINITY,
                    hi: f32::NEG_INFINITY,
                    inner: 0,
                });
                y += FRAME_HEAD;
            }
            Step::Part { label } => {
                if let Some(frame) = open.last_mut() {
                    frame.parts.push((y, label.clone()));
                }
                y += FRAME_HEAD;
            }
            Step::Close => {
                let Some(mut frame) = open.pop() else {
                    continue;
                };
                if frame.lo > frame.hi {
                    // An empty block stands at the first participant.
                    let at = centre.first().copied().unwrap_or(PAD);
                    (frame.lo, frame.hi) = (at, at);
                }
                let pad = FRAME_PAD + FRAME_STEP * frame.inner as f32;
                // The heading and every part's words fit inside the box.
                let heading = frame
                    .parts
                    .iter()
                    .map(|(_, words)| measure(Font::Sub, words) + 32.0)
                    .fold(
                        measure(Font::Label, &frame.kind) + measure(Font::Sub, &frame.label) + 40.0,
                        f32::max,
                    );
                let lo = frame.lo - pad;
                let hi = (frame.hi + pad).max(lo + heading);
                let rect = Rect {
                    x: lo,
                    y: frame.top,
                    w: hi - lo,
                    h: y - frame.top + 4.0,
                };
                y += 12.0;
                if let Some(parent) = open.last_mut() {
                    parent.inner = parent.inner.max(frame.inner + 1);
                }
                reach(&mut open, lo, hi);
                // Outer blocks are drawn first, so an inner one is put before its parent's.
                out.frames.push(Frame {
                    rect,
                    kind: frame.kind,
                    label: frame.label,
                    parts: frame.parts,
                });
            }
        }
    }
    out.frames.reverse();
    let bottom = y;
    out.lifelines = centre.iter().map(|c| (*c, PAD + head, bottom)).collect();
    // A note or block left of the first participant moves the drawing right rather than clip.
    let left = out
        .frames
        .iter()
        .map(|f| f.rect.x)
        .chain(out.notes.iter().map(|(r, _)| r.x))
        .chain(out.arrows.iter().map(|a| a.label.x))
        .fold(PAD, f32::min);
    if left < PAD {
        shift(&mut out, PAD - left);
    }
    let width = out
        .nodes
        .iter()
        .map(|n| n.rect.x + n.rect.w)
        .chain(out.arrows.iter().map(|a| a.label.x + a.label.w))
        .chain(out.arrows.iter().flat_map(|a| a.points.iter().map(|p| p.0)))
        .chain(out.frames.iter().map(|f| f.rect.x + f.rect.w))
        .chain(out.notes.iter().map(|(r, _)| r.x + r.w))
        .fold(0.0, f32::max);
    out.width = (width + PAD).ceil();
    out.height = (bottom + PAD).ceil();
    out
}

fn shift(out: &mut LensLayout, by: f32) {
    for n in &mut out.nodes {
        n.rect.x += by;
    }
    for a in &mut out.arrows {
        a.label.x += by;
        for p in &mut a.points {
            p.0 += by;
        }
    }
    for f in &mut out.frames {
        f.rect.x += by;
    }
    for (r, _) in &mut out.notes {
        r.x += by;
    }
    for l in &mut out.lifelines {
        l.0 += by;
    }
}

/// A note's words in lines no wider than [`NOTE_MAX`], its own line breaks kept.
pub fn wrap(words: &str, measure: Measure) -> Vec<String> {
    let mut out = Vec::new();
    for line in words.lines() {
        let mut current = String::new();
        for word in line.split_whitespace() {
            let tried = if current.is_empty() {
                word.to_owned()
            } else {
                format!("{current} {word}")
            };
            if !current.is_empty() && widest(Font::Sub, &tried, measure) > NOTE_MAX {
                out.push(std::mem::replace(&mut current, word.to_owned()));
            } else {
                current = tried;
            }
        }
        if !current.is_empty() {
            out.push(current);
        }
    }
    out
}
