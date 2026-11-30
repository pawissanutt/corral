//! A Mermaid fence, in an artifact's Markdown or a chat reply, read into the diagram the app
//! already draws for a lens (`model::system::lens::Diagram`): a flowchart with its nested
//! groups, shapes, styled boxes and one-way, two-way, open, dotted or thick links
//! (`mermaid_flow.rs`) or a state diagram as boxes and arrows laid out by the layered layout, a
//! sequence diagram as participants and numbered messages with its blocks and notes
//! (`mermaid_sequence.rs`), an entity-relationship diagram as entities and labelled
//! relationships (`mermaid_er.rs`). The app reads the source itself; no script runs, nothing is
//! fetched and no markup reaches a page, so a diagram cannot reach the app's credentials.
//! Anything it does not read (another diagram type, a line it does not understand, a diagram
//! past its bounds) is an error the view shows beside the source.

use corral_types::lenses::{LensStatus, RecipeLayout};

use crate::model::system::lens::{Diagram, Element};
use crate::model::system::lens_drawing::Drawing;

/// The fence's language that names a Mermaid diagram.
pub const LANGUAGE: &str = "mermaid";
/// Source bytes read at most.
pub const MAX_SOURCE: usize = 16 * 1024;
/// Boxes or participants drawn at most.
pub const MAX_NODES: usize = 80;
/// Arrows or messages drawn at most.
pub const MAX_EDGES: usize = 160;

/// Whether a fence's language names a Mermaid diagram.
pub fn is_mermaid(language: Option<&str>) -> bool {
    language.is_some_and(|language| language.trim().eq_ignore_ascii_case(LANGUAGE))
}

/// The diagram `source` describes, or why it is not drawn.
pub fn parse(source: &str) -> Result<Diagram, String> {
    if source.len() > MAX_SOURCE {
        return Err(format!(
            "it is longer than the {} KiB the app draws",
            MAX_SOURCE / 1024
        ));
    }
    let mut lines = statements(source);
    let Some((first, header)) = lines.next() else {
        return Err("it is empty".into());
    };
    // `flowchart TD; A --> B` puts statements on the header's line.
    let (header, tail) = header.split_once(';').unwrap_or((header, ""));
    let mut words = header.split_whitespace();
    let kind = words.next().unwrap_or_default();
    let options: Vec<&str> = words.collect();
    // Mermaid refuses a header it does not know, so the app does too rather than guess.
    let header_ok = match kind {
        "graph" | "flowchart" => options.len() <= 1 && options.iter().all(|d| direction(d)),
        _ => options.is_empty() && tail.trim().is_empty(),
    };
    if !header_ok {
        return Err(format!("the header “{}” is not understood", header.trim()));
    }
    let mut built = Built::default();
    let diagram = match kind {
        "graph" | "flowchart" => {
            built.drawing.across = options.iter().any(|d| matches!(*d, "LR" | "RL"));
            built.drawing.reversed = options.iter().any(|d| matches!(*d, "BT" | "RL"));
            let mut read = flow::Flow::default();
            let mut last = first;
            for (number, line) in std::iter::once((first, tail)).chain(lines) {
                last = number;
                read.line(&mut built, line)
                    .map_err(|why| at(number, &why))?;
            }
            read.finish(&mut built).map_err(|why| at(last, &why))?;
            RecipeLayout::Graph
        }
        "stateDiagram" | "stateDiagram-v2" => {
            let mut in_note = false;
            for (number, line) in lines {
                state_line(&mut built, line, &mut in_note).map_err(|why| at(number, &why))?;
            }
            RecipeLayout::Graph
        }
        "erDiagram" => {
            er::lines(&mut built, lines)?;
            RecipeLayout::Graph
        }
        "sequenceDiagram" => {
            let mut read = sequence::Sequence::default();
            let mut last = first;
            for (number, line) in lines {
                last = number;
                read.line(&mut built, line)
                    .map_err(|why| at(number, &why))?;
            }
            read.finish().map_err(|why| at(last, &why))?;
            RecipeLayout::OrderedLanes
        }
        _ => return Err(format!("“{kind}” diagrams are not drawn here")),
    };
    if built.nodes.is_empty() {
        return Err("it names nothing to draw".into());
    }
    Ok(built.diagram(diagram))
}

/// A flowchart's direction, as Mermaid names one.
fn direction(word: &str) -> bool {
    matches!(word, "TB" | "TD" | "BT" | "RL" | "LR")
}

fn at(number: usize, why: &str) -> String {
    format!("line {number}: {why}")
}

/// The source's lines that say something, numbered from one: without front matter, comments
/// and blank lines.
fn statements(source: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut front = false;
    source.lines().enumerate().filter_map(move |(at, line)| {
        let line = line.trim();
        if at == 0 && line == "---" {
            front = true;
            return None;
        }
        if front {
            front = line != "---";
            return None;
        }
        (!line.is_empty() && !line.starts_with("%%")).then_some((at + 1, line))
    })
}

#[derive(Default)]
struct Built {
    ids: Vec<String>,
    nodes: Vec<Element>,
    edges: Vec<Element>,
    drawing: Drawing,
}

impl Built {
    /// The node `id`'s index, made on first use; a label given later names it.
    fn node(&mut self, id: &str, label: Option<String>, what: &str) -> Result<usize, String> {
        if let Some(at) = self.ids.iter().position(|known| known == id) {
            if let Some(label) = label {
                self.nodes[at].label = label;
            }
            return Ok(at);
        }
        if self.nodes.len() >= MAX_NODES {
            return Err(format!("more than {MAX_NODES} boxes"));
        }
        self.ids.push(id.to_owned());
        self.nodes.push(element(
            format!("node {}", self.nodes.len()),
            what,
            label.unwrap_or_else(|| id.to_owned()),
        ));
        Ok(self.nodes.len() - 1)
    }

    fn edge(&mut self, from: usize, to: usize, label: String, what: String) -> Result<(), String> {
        if self.edges.len() >= MAX_EDGES {
            return Err(format!("more than {MAX_EDGES} arrows"));
        }
        let mut edge = element(format!("edge {}", self.edges.len()), &what, label);
        edge.ends = Some((from, to));
        self.edges.push(edge);
        Ok(())
    }

    fn diagram(self, kind: RecipeLayout) -> Diagram {
        Diagram {
            kind,
            id: LANGUAGE.into(),
            title: "Mermaid diagram".into(),
            file: String::new(),
            status: LensStatus::Current,
            derived: Vec::new(),
            evidence: Default::default(),
            commit: None,
            nodes: self.nodes,
            edges: self.edges,
            about: Vec::new(),
            failures: Vec::new(),
            not_checked: Vec::new(),
            missing: Vec::new(),
            extra: Vec::new(),
            excerpts: Vec::new(),
            drawing: self.drawing,
        }
    }
}

fn element(name: String, what: &str, label: String) -> Element {
    Element {
        name,
        what: what.to_owned(),
        label,
        ends: None,
        detail: None,
        authored: Vec::new(),
        group: None,
        marks: Vec::new(),
    }
}

/// Whether the line starts with one of `words` as a whole word.
fn starts_with_word(line: &str, words: &[&str]) -> bool {
    let first = line
        .split(|c: char| c.is_whitespace() || c == '{' || c == '[')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    words.contains(&first.as_str())
}

/// A label as it reads: without quotes and Markdown-string backticks, a line-break tag starting
/// a new line.
fn label(raw: &str) -> String {
    let trimmed = raw.trim();
    let unquoted = trimmed
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(trimmed);
    let unticked = unquoted
        .strip_prefix('`')
        .and_then(|rest| rest.strip_suffix('`'))
        .unwrap_or(unquoted);
    words(unticked)
}

/// Words as written, quotes included (a message's or a note's), a line-break tag starting a
/// new line and each line's spaces collapsed.
fn words(raw: &str) -> String {
    let mut words = raw.to_owned();
    for tag in ["<br/>", "<br />", "<br>", "<BR/>", "<BR>"] {
        words = words.replace(tag, "\n");
    }
    words
        .split('\n')
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

// State diagrams.

const STATE_SKIP: &[&str] = &["direction", "classdef", "class", "style"];
const START: &str = "[*] start";
const END: &str = "[*] end";

fn state_line(built: &mut Built, line: &str, in_note: &mut bool) -> Result<(), String> {
    let lower = line.to_ascii_lowercase();
    if *in_note {
        *in_note = lower != "end note";
        return Ok(());
    }
    if lower.starts_with("note ") {
        // A one-line note has its words after a colon; a longer one runs to `end note`.
        *in_note = !line.contains(':');
        return Ok(());
    }
    if starts_with_word(line, STATE_SKIP) {
        return Ok(());
    }
    // Composite and concurrent states, forks, joins and choices: drawn flat, their inner
    // start and end would merge with the diagram's and a choice would read as a state.
    if line.contains(['{', '}']) || line.contains("<<") || line == "--" {
        return Err(format!("“{line}” is a structure not drawn here"));
    }
    if let Some((from, to)) = line.split_once("-->") {
        let (to, words) = match to.split_once(':') {
            Some((to, words)) => (to, label(words)),
            None => (to, String::new()),
        };
        let from = state_end(built, from.trim(), START)?;
        let to = state_end(built, to.trim(), END)?;
        return built.edge(from, to, words, "Transition".into());
    }
    if let Some(declared) = line.strip_prefix("state ") {
        let declared = declared.trim();
        // `state "Long words" as Id`, `state Id`.
        if let Some((words, id)) = declared.split_once(" as ") {
            built.node(id.trim(), Some(label(words)), "State")?;
        } else {
            let id = declared.split_whitespace().next().unwrap_or_default();
            if id.is_empty() {
                return Err("a state without a name".into());
            }
            built.node(id, None, "State")?;
        }
        return Ok(());
    }
    if let Some((id, words)) = line.split_once(':') {
        built.node(state_id(id.trim())?, Some(label(words)), "State")?;
        return Ok(());
    }
    built.node(state_id(line)?, None, "State").map(|_| ())
}

/// A transition's end: `[*]` is the start on the left and the end on the right.
fn state_end(built: &mut Built, id: &str, star: &str) -> Result<usize, String> {
    if id == "[*]" {
        let words = if star == START { "Start" } else { "End" };
        return built.node(star, Some(words.into()), "State");
    }
    built.node(state_id(id)?, None, "State")
}

fn state_id(id: &str) -> Result<&str, String> {
    let valid = !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if valid {
        Ok(id)
    } else {
        Err(format!("“{id}” is not understood"))
    }
}

#[path = "mermaid_er.rs"]
mod er;

#[path = "mermaid_flow.rs"]
mod flow;

#[path = "mermaid_sequence.rs"]
mod sequence;

#[cfg(test)]
#[path = "mermaid_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "mermaid_fixture_tests.rs"]
pub(crate) mod fixture_tests;
