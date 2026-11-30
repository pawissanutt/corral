//! What a diagram read from Mermaid says beyond a lens's boxes and arrows: a flowchart's
//! groups, its boxes' shapes and styles and its links' kinds, a sequence's blocks and notes.
//! A lens leaves all of it empty and draws as before.

/// A colour a diagram names for itself, as red, green and blue.
pub type Rgb = [u8; 3];

/// How one box is drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Shape {
    /// A lens's state: a pill.
    #[default]
    Pill,
    /// A box with slightly rounded corners: Mermaid's `[x]` and most shapes.
    Box,
    /// `(x)`, `([x])`, `((x))`: well rounded.
    Round,
    /// `[(x)]`: a store.
    Cylinder,
    /// `{x}`: a decision.
    Diamond,
}

/// The style a diagram gives a box or group, from its `classDef`, `class`, `:::` and `style`
/// statements; only these safe tokens are read, never arbitrary CSS.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Look {
    pub fill: Option<Rgb>,
    pub stroke: Option<Rgb>,
    pub text: Option<Rgb>,
    /// `stroke-dasharray`: drawn dashed (a planned box).
    pub dashed: bool,
}

impl Look {
    /// `self` with every token `other` sets.
    pub fn over(self, other: Look) -> Look {
        Look {
            fill: other.fill.or(self.fill),
            stroke: other.stroke.or(self.stroke),
            text: other.text.or(self.text),
            dashed: self.dashed || other.dashed,
        }
    }
}

/// A link's line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Line {
    #[default]
    Solid,
    /// Dotted or dashed: `-.->`, a sequence's `-->>` reply.
    Dashed,
    /// `==>`.
    Thick,
}

/// How a link is drawn: its line and which ends carry a head.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link {
    pub line: Line,
    /// A head at the target.
    pub head: bool,
    /// A head at the source too: a two-way link.
    pub back: bool,
}

impl Default for Link {
    fn default() -> Self {
        Link {
            line: Line::Solid,
            head: true,
            back: false,
        }
    }
}

/// A flowchart's `subgraph`: its caption, the group it sits in and its look.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Group {
    pub id: String,
    pub label: String,
    /// Index of the enclosing group, none at the top.
    pub parent: Option<usize>,
    pub look: Look,
}

impl Group {
    /// The caption on one line, as its frame shows it.
    pub fn caption(&self) -> String {
        self.label.lines().collect::<Vec<_>>().join(" · ")
    }
}

/// A step of a sequence, in file order.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// A message, by index in `Diagram.edges`.
    Message(usize),
    /// A block opens: its keyword (`alt`, `loop`…) and its words.
    Open { kind: String, label: String },
    /// The block's next part (`else`, `and`, `option`) and its words.
    Part { label: String },
    /// The innermost open block ends.
    Close,
    /// A note over or beside participants (indexes), from the first to the last.
    Note {
        from: usize,
        to: usize,
        side: Side,
        text: String,
    },
}

/// Where a note stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Over,
    Left,
    Right,
}

/// What the Mermaid source adds to the diagram; `Drawing::default()` for a lens.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Drawing {
    /// Whether a flowchart runs left to right (`LR`, `RL`) rather than down.
    pub across: bool,
    /// Whether it runs against that way (`BT`, `RL`): its boxes placed from the bottom or right.
    pub reversed: bool,
    pub groups: Vec<Group>,
    /// Each node's group, by index in `Diagram.nodes`; none at the top or for a lens.
    pub member: Vec<Option<usize>>,
    /// Each node's shape and look; a lens has none and draws pills.
    pub shapes: Vec<(Shape, Look)>,
    /// Each edge's link; a lens has none and draws one-way arrows.
    pub links: Vec<Link>,
    /// A sequence's steps; empty when its messages are its only steps.
    pub steps: Vec<Step>,
}

impl Drawing {
    pub fn shape(&self, node: usize) -> (Shape, Look) {
        self.shapes.get(node).copied().unwrap_or_default()
    }

    pub fn link(&self, edge: usize) -> Link {
        self.links.get(edge).copied().unwrap_or_default()
    }

    pub fn member(&self, node: usize) -> Option<usize> {
        self.member.get(node).copied().flatten()
    }

    /// The groups `group` sits in, itself first.
    pub fn chain(&self, group: Option<usize>) -> Vec<usize> {
        let mut out = Vec::new();
        let mut at = group;
        while let Some(g) = at {
            // A parent always comes before its child, so the walk ends.
            if out.contains(&g) {
                break;
            }
            out.push(g);
            at = self.groups.get(g).and_then(|g| g.parent);
        }
        out
    }
}
