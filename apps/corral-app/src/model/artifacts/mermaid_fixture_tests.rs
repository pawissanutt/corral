//! T-2190: the four fences of the saved artifact `virsist:22`, exactly as stored, must read
//! with their groups, links, looks, blocks and notes, and lay out without a member outside its
//! group, overlapping groups or a block that misses its messages.

use super::*;
use crate::model::system::layout::{Font, Rect};
use crate::model::system::lens_drawing::{Line, Shape, Side, Step};
use crate::model::system::lens_layout::{LensLayout, layout};

pub(crate) const VIRSIST: &str = include_str!("testdata/virsist-22.md");

/// The Mermaid fences of `markdown`, in order.
pub(crate) fn fences(markdown: &str) -> Vec<String> {
    let (mut out, mut open) = (Vec::new(), None::<String>);
    for line in markdown.lines() {
        match &mut open {
            Some(code) if line.trim() == "```" => {
                out.push(std::mem::take(code));
                open = None;
            }
            Some(code) => {
                code.push_str(line);
                code.push('\n');
            }
            None if line.trim() == "```mermaid" => open = Some(String::new()),
            None => {}
        }
    }
    out
}

fn measure(_: Font, words: &str) -> f32 {
    words.chars().count() as f32 * 7.0
}

fn node(d: &Diagram, label: &str) -> usize {
    d.nodes
        .iter()
        .position(|n| n.label.starts_with(label))
        .unwrap_or_else(|| panic!("no node {label}"))
}

fn group(d: &Diagram, id: &str) -> usize {
    d.drawing
        .groups
        .iter()
        .position(|g| g.id == id)
        .unwrap_or_else(|| panic!("no group {id}"))
}

fn edge(d: &Diagram, from: &str, to: &str) -> usize {
    let (a, b) = (node(d, from), node(d, to));
    d.edges
        .iter()
        .position(|e| e.ends == Some((a, b)))
        .unwrap_or_else(|| panic!("no edge {from} → {to}"))
}

fn within(inner: Rect, outer: Rect) -> bool {
    inner.x >= outer.x - 0.5
        && inner.y >= outer.y - 0.5
        && inner.x + inner.w <= outer.x + outer.w + 0.5
        && inner.y + inner.h <= outer.y + outer.h + 0.5
}

/// Every box inside each group that holds it, and sibling groups apart.
fn groups_hold_their_members(d: &Diagram, placed: &LensLayout) {
    let rect = |g: usize| placed.groups.iter().find(|(i, _)| *i == g).unwrap().1;
    for (n, b) in placed.nodes.iter().enumerate() {
        for g in d.drawing.chain(d.drawing.member(n)) {
            assert!(
                within(b.rect, rect(g)),
                "{} outside {}",
                d.nodes[n].label,
                g
            );
        }
    }
    for (a, ga) in d.drawing.groups.iter().enumerate() {
        for (b, gb) in d.drawing.groups.iter().enumerate().skip(a + 1) {
            if ga.parent == gb.parent {
                assert!(!rect(a).overlaps(&rect(b)), "{} overlaps {}", ga.id, gb.id);
            }
        }
    }
}

#[test]
fn the_processes_fence_keeps_nested_groups_two_way_dashed_links_and_planned_boxes() {
    let d = parse(&fences(VIRSIST)[0]).unwrap();
    assert!(d.drawing.across);
    let (win, app, wsl) = (group(&d, "win"), group(&d, "app"), group(&d, "wsl"));
    assert_eq!(d.drawing.groups[app].parent, Some(win));
    assert_eq!(d.drawing.groups[app].label, "virsist.exe: Rust + GPUI");
    assert_eq!(d.drawing.member(node(&d, "Studio")), Some(app));
    assert_eq!(d.drawing.member(node(&d, "Python voice")), Some(win));
    assert_eq!(d.drawing.member(node(&d, "corrald-next")), Some(wsl));
    assert_eq!(d.drawing.member(node(&d, "OpenAI")), None);
    assert_eq!(d.nodes.len(), 13);
    assert_eq!(d.edges.len(), 13);
    assert_eq!(
        d.nodes[node(&d, "Studio")].label,
        "Studio · overlay · the Line\n(desktop/*)"
    );
    let bridge = edge(&d, "Brain", "Python voice");
    assert_eq!(d.edges[bridge].label, "turn-tagged requests\n(bridge.rs)");
    assert!(d.drawing.link(bridge).back && d.drawing.link(bridge).head);
    let key = edge(&d, "Python voice", "Windows Credential");
    assert_eq!(d.drawing.link(key).line, Line::Dashed);
    assert!(!d.drawing.link(key).back);
    assert!(!d.drawing.link(edge(&d, "Witness", "Body")).back);
    let desk = node(&d, "Desk window");
    assert!(d.drawing.shape(desk).1.dashed);
    assert!(!d.drawing.shape(node(&d, "Brain")).1.dashed);
    assert_eq!(d.drawing.shape(node(&d, "LOCALAPPDATA")).0, Shape::Cylinder);
    let placed = layout(&d, 700.0, &measure);
    groups_hold_their_members(&d, &placed);
    assert_eq!(placed.arrows.len(), d.edges.len());
}

#[test]
fn the_modules_fence_keeps_its_two_groups_and_every_dependency() {
    let d = parse(&fences(VIRSIST)[1]).unwrap();
    assert!(!d.drawing.across);
    let (portable, desktop) = (group(&d, "portable"), group(&d, "desktop"));
    assert_eq!(d.drawing.member(node(&d, "frontdoor")), Some(portable));
    assert_eq!(d.drawing.member(node(&d, "conversation")), Some(desktop));
    assert_eq!(d.drawing.member(node(&d, "bridge")), None);
    assert_eq!(d.nodes.len(), 19);
    assert_eq!(d.edges.len(), 18);
    edge(&d, "conversation", "frontdoor");
    edge(&d, "frontdoor", "brain");
    edge(&d, "world", "life");
    let placed = layout(&d, 700.0, &measure);
    groups_hold_their_members(&d, &placed);
}

#[test]
fn the_gated_write_fence_keeps_aliases_order_alternatives_and_the_spanning_note() {
    let d = parse(&fences(VIRSIST)[2]).unwrap();
    assert_eq!(d.kind, RecipeLayout::OrderedLanes);
    let names: Vec<_> = d.nodes.iter().map(|n| n.label.as_str()).collect();
    assert_eq!(
        names,
        [
            "Owner",
            "Front door\n(Ambient · Line · Discuss)",
            "Brain",
            "Model",
            "Gate",
            "Line card",
            "Corral port"
        ]
    );
    assert_eq!(d.nodes[0].what, "Actor");
    assert_eq!(d.edges.len(), 10);
    assert_eq!(d.edges[0].label, "\"Land T-42\"");
    assert_eq!(d.edges[3].ends, Some((3, 2)));
    assert_eq!(d.drawing.link(3).line, Line::Dashed);
    assert_eq!(d.drawing.link(0).line, Line::Solid);
    let steps = &d.drawing.steps;
    assert_eq!(steps.len(), 14);
    assert_eq!(
        steps[6],
        Step::Open {
            kind: "alt".into(),
            label: "Low-risk (New · Reply · Comment)".into()
        }
    );
    assert_eq!(steps[7], Step::Message(6));
    assert!(matches!(&steps[8], Step::Part { label } if label.starts_with("Consequential")));
    assert_eq!(steps[9], Step::Message(7));
    assert_eq!(steps[10], Step::Close);
    let Step::Note {
        from,
        to,
        side,
        text,
    } = &steps[13]
    else {
        panic!("the note is missing: {:?}", steps[13]);
    };
    assert_eq!((*from, *to, *side), (4, 6, Side::Over));
    assert!(text.ends_with("Nothing is sent."));
    let placed = layout(&d, 700.0, &measure);
    assert_eq!(placed.frames.len(), 1);
    let frame = &placed.frames[0];
    assert_eq!(frame.parts.len(), 1);
    for message in [6, 7] {
        let a = placed.arrows.iter().find(|a| a.edge == message).unwrap();
        assert!(within(a.label, frame.rect), "message {message} outside alt");
    }
    let (note, _) = &placed.notes[0];
    let (g, c) = (placed.lifelines[4].0, placed.lifelines[6].0);
    assert!(
        note.x <= g && note.x + note.w >= c,
        "the note spans Gate to Corral port"
    );
    let last = placed.arrows.iter().find(|a| a.edge == 9).unwrap();
    assert!(note.y > last.label.y, "the note follows the last message");
}

#[test]
fn the_roadmap_fence_keeps_its_status_groups_and_classes() {
    let d = parse(&fences(VIRSIST)[3]).unwrap();
    assert_eq!(d.drawing.groups.len(), 4);
    assert_eq!(
        d.drawing.member(node(&d, "V5 Desk")),
        Some(group(&d, "upnext"))
    );
    let done = d.drawing.shape(node(&d, "First milestone")).1;
    assert_eq!(done.fill, Some([0x1f, 0x5f, 0x3a]));
    assert_eq!(done.text, Some([0xff, 0xff, 0xff]));
    let wip = d.drawing.shape(node(&d, "3.5 Heart")).1;
    assert_eq!(wip.fill, Some([0x7a, 0x5a, 0x10]));
    assert_eq!(
        d.drawing.shape(node(&d, "V5 Desk")).1.fill,
        Some([0x1d, 0x4e, 0x89])
    );
    assert_eq!(d.drawing.shape(node(&d, "V6 Look")).1.fill, None);
    assert_eq!(d.edges.len(), 12);
    let placed = layout(&d, 700.0, &measure);
    groups_hold_their_members(&d, &placed);
}

/// A link out of a group must not run over the group's other members: `A --> Z` drawn down
/// through B and C read as `C --> Z`.
#[test]
fn a_link_leaving_a_group_runs_clear_of_its_other_members() {
    let d = parse("flowchart TD\nsubgraph S\nA --> B --> C\nend\nA --> Z\n").unwrap();
    let placed = layout(&d, 700.0, &measure);
    let out = edge(&d, "A", "Z");
    let points = &placed.arrows.iter().find(|a| a.edge == out).unwrap().points;
    for member in ["B", "C"] {
        let r = placed.nodes[node(&d, member)].rect;
        // As the canvas draws a top-down step: an S-curve, its handles halfway down.
        let over = points.windows(2).any(|pair| {
            let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
            let my = (y0 + y1) / 2.0;
            (0..=40).any(|i| {
                let t = i as f32 / 40.0;
                let u = 1.0 - t;
                let (a, b, c, e) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                let x = (a + b) * x0 + (c + e) * x1;
                let y = a * y0 + (b + c) * my + e * y1;
                x > r.x && x < r.x + r.w && y > r.y && y < r.y + r.h
            })
        });
        assert!(!over, "A → Z runs over {member}: {points:?}");
    }
}

/// An `else` part's words must fit inside its block's box, however short its messages.
#[test]
fn a_blocks_box_holds_its_longest_part() {
    let words = "the owner holds to allow for half a second, speech refused";
    let d = parse(&format!(
        "sequenceDiagram\nalt ok\nA->>B: x\nelse {words}\nA->>B: y\nend\n"
    ))
    .unwrap();
    let placed = layout(&d, 700.0, &measure);
    let frame = &placed.frames[0];
    assert!(
        frame.rect.w >= measure(Font::Sub, words),
        "{:?}",
        frame.rect
    );
    assert!(frame.rect.x + frame.rect.w <= placed.width);
}
