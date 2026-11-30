//! Places a Mermaid flowchart with its groups: each group is laid out on its own by the
//! layered layout (its boxes and the groups inside it, those as one box each), then placed
//! as one box in the group around it, so a group's members stay inside its frame and groups
//! never overlap. A link inside one group follows that group's route; a link between groups
//! follows the route between the groups that hold its ends at the level where they part, then
//! runs on to its own boxes. A flowchart that runs left to right is laid out sideways, unless
//! it would not fit the room and lying down would be narrower.

use std::collections::BTreeMap;

use super::layered::{LEdge, layered};
use super::layout::{Font, Measure, Rect};
use super::lens::Diagram;
use super::lens_layout::{
    Arrow, LOOP, LensLayout, NodeBox, PAD, clear, in_lane, label_size, middle, node_height,
    node_width, node_words,
};

/// Room inside a group's frame around what it holds.
const GROUP_PAD: f32 = 12.0;
/// A group's caption row.
const CAPTION: f32 = 20.0;

/// A link's route at the level where its ends part.
#[derive(Default)]
struct Route {
    edge: usize,
    points: Vec<(f32, f32)>,
    /// For a link with an end in a group at that level: the group of each end (none for a box
    /// placed there itself) and its lane; only the route's bends are kept.
    bridged: Option<(Option<usize>, Option<usize>, usize)>,
}

/// What one level holds, placed from its own top left.
#[derive(Default)]
struct Level {
    w: f32,
    h: f32,
    nodes: Vec<(usize, Rect)>,
    groups: Vec<(usize, Rect)>,
    /// Each link's route; `true` when an end was a group's frame, so only its bends are kept.
    routes: Vec<Route>,
}

impl Level {
    fn shifted(mut self, dx: f32, dy: f32) -> Level {
        for (_, r) in self.nodes.iter_mut().chain(self.groups.iter_mut()) {
            r.x += dx;
            r.y += dy;
        }
        for route in &mut self.routes {
            for p in &mut route.points {
                p.0 += dx;
                p.1 += dy;
            }
        }
        self
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Item {
    Node(usize),
    Group(usize),
}

pub fn graph(diagram: &Diagram, room: f32, measure: Measure) -> LensLayout {
    let across = diagram.drawing.across;
    let mut placed = place(diagram, room, measure, across);
    if across && placed.width > room {
        let down = place(diagram, room, measure, false);
        if down.width < placed.width {
            placed = down;
        }
    }
    if diagram.drawing.reversed {
        mirror(&mut placed);
    }
    placed
}

/// The drawing turned end for end along its flow: what ran down runs up, right runs left.
fn mirror(placed: &mut LensLayout) {
    let (across, w, h) = (placed.across, placed.width, placed.height);
    let flip = |r: &mut Rect| {
        if across {
            r.x = w - r.x - r.w;
        } else {
            r.y = h - r.y - r.h;
        }
    };
    for n in &mut placed.nodes {
        flip(&mut n.rect);
    }
    for (_, r) in &mut placed.groups {
        flip(r);
    }
    for a in &mut placed.arrows {
        flip(&mut a.label);
        for p in &mut a.points {
            if across {
                p.0 = w - p.0;
            } else {
                p.1 = h - p.1;
            }
        }
    }
}

fn place(diagram: &Diagram, room: f32, measure: Measure, across: bool) -> LensLayout {
    let sizes: Vec<(f32, f32)> = diagram
        .nodes
        .iter()
        .map(|n| {
            let words = node_words(n);
            (node_width(&words, measure), node_height(&words))
        })
        .collect();
    let top = level(diagram, None, &sizes, room, across, measure).shifted(PAD, PAD);
    let mut out = LensLayout {
        across,
        ..LensLayout::default()
    };
    let mut rects = vec![
        Rect {
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0
        };
        diagram.nodes.len()
    ];
    for (node, rect) in &top.nodes {
        if let Some(slot) = rects.get_mut(*node) {
            *slot = *rect;
        }
    }
    out.nodes = rects
        .iter()
        .enumerate()
        .map(|(node, rect)| NodeBox { node, rect: *rect })
        .collect();
    let mut groups = top.groups;
    // Outer groups first, so an inner frame is drawn over its parent's.
    groups.sort_by_key(|(g, _)| diagram.drawing.chain(Some(*g)).len());
    out.groups = groups;
    let mut taken: Vec<Rect> = out.nodes.iter().map(|n| n.rect).collect();
    taken.extend(out.groups.iter().map(|(_, r)| Rect { h: CAPTION, ..*r }));
    let mut width = top.w + 2.0 * PAD;
    let mut height = top.h + 2.0 * PAD;
    // Links between the same two boxes (either way) share a route, and repeats on one box
    // share a loop: each takes its own lane so no stroke hides another.
    let mut pairs: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for (a, b) in diagram.edges.iter().filter_map(|e| e.ends) {
        *pairs.entry((a.min(b), a.max(b))).or_default() += 1;
    }
    let mut lanes: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    for (edge, e) in diagram.edges.iter().enumerate() {
        let Some((a, b)) = e.ends else { continue };
        let (w, h) = label_size(diagram, edge, measure);
        let lane = lanes.entry((a.min(b), a.max(b))).or_default();
        let k = *lane;
        *lane += 1;
        let (points, at) = if a == b {
            let Some(r) = rects.get(a) else { continue };
            let (x, cy) = (r.x + r.w, r.y + r.h / 2.0);
            let reach = LOOP + 14.0 * k as f32;
            // A loop on a first-row box stays inside the drawing.
            let rise = (16.0 + 4.0 * k as f32).min(r.h / 2.0 + PAD - 1.0);
            let points = vec![
                (x, cy - 8.0),
                (x + reach, cy - rise),
                (x + reach, cy + rise),
                (x, cy + 8.0),
            ];
            (points, (x + reach + 6.0 + w / 2.0, cy))
        } else {
            let Some(Route {
                points: route,
                bridged,
                ..
            }) = top.routes.iter().find(|r| r.edge == edge)
            else {
                continue;
            };
            let (Some(ra), Some(rb)) = (rects.get(a), rects.get(b)) else {
                continue;
            };
            let count = pairs.get(&(a.min(b), a.max(b))).copied().unwrap_or(1);
            let frame = |g: Option<usize>| {
                let g = g?;
                out.groups.iter().find(|(i, _)| *i == g).map(|(_, r)| *r)
            };
            let points = if let Some((ga, gb, lane)) = *bridged {
                let others: Vec<Rect> = rects
                    .iter()
                    .enumerate()
                    .filter(|(n, _)| *n != a && *n != b)
                    .map(|(_, r)| *r)
                    .collect();
                let ends = Ends {
                    a: *ra,
                    b: *rb,
                    fa: frame(ga),
                    fb: frame(gb),
                };
                bridge(route, &ends, lane, &others, across)
            } else if across {
                // Lanes spread across the flow: sideways links spread up and down.
                let turn = |p: &(f32, f32)| (p.1, p.0);
                let boxes = [*ra, *rb].map(|r| Rect {
                    x: r.y,
                    y: r.x,
                    w: r.h,
                    h: r.w,
                });
                let turned: Vec<_> = route.iter().map(turn).collect();
                in_lane(&turned, k, count, &boxes)
                    .iter()
                    .map(turn)
                    .collect()
            } else {
                in_lane(route, k, count, &[*ra, *rb])
            };
            let at = middle(&points);
            (points, at)
        };
        let label = if e.label.is_empty() {
            Rect {
                x: at.0,
                y: at.1,
                w: 0.0,
                h: 0.0,
            }
        } else {
            clear(
                Rect {
                    x: at.0 - w / 2.0,
                    y: at.1 - h / 2.0,
                    w,
                    h,
                },
                &taken,
            )
        };
        taken.push(label);
        width = width.max(label.x + label.w + PAD);
        height = height.max(label.y + label.h + PAD);
        for p in &points {
            width = width.max(p.0 + PAD);
            height = height.max(p.1 + PAD);
        }
        out.arrows.push(Arrow {
            edge,
            points,
            label,
        });
    }
    out.width = width.ceil();
    out.height = height.ceil();
    out
}

/// A level's items laid out: the boxes directly in `scope` and the groups directly inside it.
fn level(
    diagram: &Diagram,
    scope: Option<usize>,
    sizes: &[(f32, f32)],
    room: f32,
    across: bool,
    measure: Measure,
) -> Level {
    let drawing = &diagram.drawing;
    let mut items: Vec<Item> = (0..diagram.nodes.len())
        .filter(|&n| drawing.member(n) == scope)
        .map(Item::Node)
        .collect();
    let mut inner: Vec<Option<Level>> = items.iter().map(|_| None).collect();
    let mut item_sizes: Vec<(f32, f32)> = items
        .iter()
        .map(|item| match item {
            Item::Node(n) => sizes.get(*n).copied().unwrap_or((84.0, 34.0)),
            Item::Group(_) => (0.0, 0.0),
        })
        .collect();
    for (g, group) in drawing.groups.iter().enumerate() {
        if group.parent != scope {
            continue;
        }
        let sub = level(diagram, Some(g), sizes, room, across, measure);
        let caption = measure(Font::Label, &group.caption()) + 2.0 * GROUP_PAD;
        let w = sub.w.max(caption) + 2.0 * GROUP_PAD;
        let h = sub.h + CAPTION + 2.0 * GROUP_PAD;
        items.push(Item::Group(g));
        item_sizes.push((w, h));
        inner.push(Some(sub));
    }
    // The item at this level that holds `node`.
    let item_of = |node: usize| -> Option<usize> {
        let chain = drawing.chain(drawing.member(node));
        let holder = match scope {
            None => chain.last().copied().map(Item::Group),
            Some(s) => {
                let at = chain.iter().position(|g| *g == s)?;
                at.checked_sub(1).map(|i| Item::Group(chain[i]))
            }
        };
        let holder = holder.unwrap_or(Item::Node(node));
        items.iter().position(|item| *item == holder)
    };
    let edges: Vec<LEdge> = diagram
        .edges
        .iter()
        .enumerate()
        .filter_map(|(index, e)| {
            let (a, b) = e.ends?;
            let (a, b) = (item_of(a)?, item_of(b)?);
            (a != b).then_some(LEdge {
                index,
                a,
                b,
                pri: 1.0,
            })
        })
        .collect();
    let flip = |(w, h): (f32, f32)| if across { (h, w) } else { (w, h) };
    let laid_sizes: Vec<(f32, f32)> = item_sizes.iter().map(|s| flip(*s)).collect();
    let none = vec![false; items.len()];
    let limit = if across {
        900.0
    } else {
        (room - 2.0 * PAD).max(320.0)
    };
    let g = layered(
        &laid_sizes,
        &edges,
        &none,
        &none,
        limit,
        (false, false),
        None,
    );
    let turn = |r: &Rect| {
        if across {
            Rect {
                x: r.y,
                y: r.x,
                w: r.h,
                h: r.w,
            }
        } else {
            *r
        }
    };
    let mut out = Level {
        w: if across { g.height } else { g.width },
        h: if across { g.width } else { g.height },
        ..Level::default()
    };
    for ((item, rect), sub) in items.iter().zip(&g.pos).zip(inner) {
        let rect = turn(rect);
        match item {
            Item::Node(n) => out.nodes.push((*n, rect)),
            Item::Group(group) => {
                out.groups.push((*group, rect));
                if let Some(sub) = sub {
                    let dx = rect.x + (rect.w - sub.w) / 2.0;
                    let sub = sub.shifted(dx, rect.y + CAPTION + GROUP_PAD);
                    out.nodes.extend(sub.nodes);
                    out.groups.extend(sub.groups);
                    out.routes.extend(sub.routes);
                }
            }
        }
    }
    // Links between the same two items, one of them a group, would share one route through
    // its frame: each runs straight to its own boxes instead, its bends in a lane of its own.
    let mut lanes: Vec<((usize, usize), usize)> = Vec::new();
    for (edge, points) in g.routes {
        let Some(link) = edges.iter().find(|l| l.index == edge) else {
            continue;
        };
        let points: Vec<(f32, f32)> = points
            .iter()
            .map(|&(x, y)| if across { (y, x) } else { (x, y) })
            .collect();
        let direct = matches!(
            (items.get(link.a), items.get(link.b)),
            (Some(Item::Node(_)), Some(Item::Node(_)))
        );
        if direct {
            out.routes.push(Route {
                edge,
                points,
                bridged: None,
            });
            continue;
        }
        let pair = (link.a.min(link.b), link.a.max(link.b));
        let k = match lanes.iter_mut().find(|(p, _)| *p == pair) {
            Some((_, k)) => {
                *k += 1;
                *k
            }
            None => {
                lanes.push((pair, 0));
                0
            }
        };
        let shift = 14.0 * k.div_ceil(2) as f32 * if k % 2 == 1 { 1.0 } else { -1.0 };
        let bends = points
            .iter()
            .skip(1)
            .take(points.len().saturating_sub(2))
            .map(|&(x, y)| {
                if across {
                    (x, y + shift)
                } else {
                    (x + shift, y)
                }
            })
            .collect();
        let group = |at: usize| match items.get(at) {
            Some(Item::Group(g)) => Some(*g),
            _ => None,
        };
        out.routes.push(Route {
            edge,
            points: bends,
            bridged: Some((group(link.a), group(link.b), k)),
        });
    }
    out
}

/// A bridged link's boxes and the frames of the groups that hold them at the level it parts.
struct Ends {
    a: Rect,
    b: Rect,
    fa: Option<Rect>,
    fb: Option<Rect>,
}

/// A link between boxes in different groups: from the side of its box facing its first bend
/// (else the other box), through its bends, to the side of the other box facing its last.
/// Where that would run over another box (a member below it in its own group), it leaves its
/// group's frame sideways instead and runs outside it, in its lane, and enters the other
/// group's frame the same way, so it never reads as a link from a box it passes.
fn bridge(
    bends: &[(f32, f32)],
    ends: &Ends,
    lane: usize,
    others: &[Rect],
    across: bool,
) -> Vec<(f32, f32)> {
    let centre = |r: Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let (a, b) = (ends.a, ends.b);
    let mut direct = Vec::with_capacity(bends.len() + 2);
    direct.push(side(a, bends.first().copied().unwrap_or(centre(b)), across));
    direct.extend_from_slice(bends);
    direct.push(side(b, bends.last().copied().unwrap_or(centre(a)), across));
    if !crosses(&direct, others) {
        return direct;
    }
    // Worked out top-down; a left-to-right drawing turns into it and back.
    let p = |p: (f32, f32)| if across { (p.1, p.0) } else { p };
    let r = |r: Rect| {
        if across {
            Rect {
                x: r.y,
                y: r.x,
                w: r.h,
                h: r.w,
            }
        } else {
            r
        }
    };
    let (a, b) = (r(a), r(b));
    let gap = 8.0 + 6.0 * lane as f32;
    let down = b.y + b.h / 2.0 >= a.y + a.h / 2.0;
    let mut out = Vec::with_capacity(bends.len() + 6);
    match ends.fa.map(r) {
        Some(f) => {
            let x = f.x + f.w + gap;
            out.push((a.x + a.w, a.y + a.h / 2.0));
            out.push((x, a.y + a.h / 2.0));
            out.push((x, if down { f.y + f.h + gap } else { f.y - gap }));
        }
        None => out.push(side(a, centre(b), false)),
    }
    out.extend(bends.iter().map(|q| p(*q)));
    match ends.fb.map(r) {
        Some(f) => {
            let x = f.x - gap;
            out.push((x, if down { f.y - gap } else { f.y + f.h + gap }));
            out.push((x, b.y + b.h / 2.0));
            out.push((b.x, b.y + b.h / 2.0));
        }
        None => {
            let from = out.last().copied().unwrap_or(centre(a));
            out.push(side(b, from, false));
        }
    }
    out.into_iter().map(p).collect()
}

/// Whether the polyline through `points` runs over any of `boxes`.
fn crosses(points: &[(f32, f32)], boxes: &[Rect]) -> bool {
    let inside = |(x, y): (f32, f32)| {
        boxes
            .iter()
            .any(|r| x > r.x + 2.0 && x < r.x + r.w - 2.0 && y > r.y + 2.0 && y < r.y + r.h - 2.0)
    };
    points.windows(2).any(|pair| {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        let steps = ((x1 - x0).abs().max((y1 - y0).abs()) / 6.0).ceil().max(1.0) as usize;
        (0..=steps).any(|i| {
            let t = i as f32 / steps as f32;
            inside((x0 + (x1 - x0) * t, y0 + (y1 - y0) * t))
        })
    })
}

/// The middle of the side of `r` that faces `toward`, along the flow's axis.
fn side(r: Rect, toward: (f32, f32), across: bool) -> (f32, f32) {
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    if across {
        let x = if toward.0 >= cx { r.x + r.w } else { r.x };
        (x, cy)
    } else {
        let y = if toward.1 >= cy { r.y + r.h } else { r.y };
        (cx, y)
    }
}
