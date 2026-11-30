//! A Mermaid sequence diagram read into participants and numbered messages in file order, with
//! its blocks (`alt`/`else`, `opt`, `loop`, `par`/`and`, `critical`/`option`, `break`, `rect`)
//! and notes as steps between them, so a conditional message never reads as an unconditional
//! one.

use super::{Built, label, starts_with_word, words};
use crate::model::system::lens_drawing::{Line, Link, Side, Step};

/// Blocks open at once, at most.
const MAX_DEPTH: usize = 8;
/// Steps that are not messages (blocks and notes), at most.
const MAX_OTHER: usize = 120;

/// What changes no message: numbering (messages are numbered anyway), activation bars, the
/// title and participants' menus.
const SKIP: &[&str] = &[
    "autonumber",
    "activate",
    "deactivate",
    "title",
    "link",
    "links",
];
/// Blocks a message sits in.
const BLOCKS: &[&str] = &["loop", "alt", "opt", "par", "critical", "break", "rect"];
/// A block's next part.
const PARTS: &[&str] = &["else", "and", "option"];
/// Participants' boxes and lifetimes: drawn without them the diagram would say something else.
const REFUSED: &[&str] = &["box", "create", "destroy"];
/// Message arrows, longest first so `-->>` is not read as `-->`.
const MESSAGES: &[&str] = &[
    "<<-->>", "<<->>", "-->>", "->>", "-->", "--x", "--)", "->", "-x", "-)",
];

#[derive(Default)]
pub(super) struct Sequence {
    /// Each open block's keyword.
    open: Vec<String>,
    other: usize,
}

impl Sequence {
    pub(super) fn line(&mut self, built: &mut Built, line: &str) -> Result<(), String> {
        for word in ["participant ", "actor "] {
            let head = line.get(..word.len());
            if line.len() > word.len() && head.is_some_and(|h| h.eq_ignore_ascii_case(word)) {
                let declared = line[word.len()..].trim();
                let (id, words) = match declared.split_once(" as ") {
                    Some((id, words)) => (id.trim(), Some(label(words))),
                    None => (declared, None),
                };
                let what = if word == "actor " {
                    "Actor"
                } else {
                    "Participant"
                };
                built.node(&label(id), words, what)?;
                return Ok(());
            }
        }
        if starts_with_word(line, SKIP) {
            return Ok(());
        }
        let first = first_word(line);
        if first == "note" {
            return self.note(built, line);
        }
        if first == "end" && line.trim().len() == 3 {
            self.open
                .pop()
                .ok_or_else(|| "“end” closes no block".to_owned())?;
            return self.step(built, Step::Close);
        }
        if BLOCKS.contains(&first.as_str()) {
            if self.open.len() >= MAX_DEPTH {
                return Err(format!("blocks nested deeper than {MAX_DEPTH}"));
            }
            let words = line[first.len()..].trim();
            let words = if first == "rect" { "" } else { words };
            self.open.push(first.clone());
            return self.step(
                built,
                Step::Open {
                    kind: first,
                    label: label(words),
                },
            );
        }
        if PARTS.contains(&first.as_str()) {
            let fits = matches!(
                (self.open.last().map(String::as_str), first.as_str()),
                (Some("alt"), "else") | (Some("par"), "and") | (Some("critical"), "option")
            );
            if !fits {
                return Err(format!("“{first}” stands outside its block"));
            }
            let words = label(line[first.len()..].trim());
            return self.step(built, Step::Part { label: words });
        }
        if REFUSED.contains(&first.as_str()) {
            return Err(format!("“{first}” blocks are not drawn here"));
        }
        message(built, line)
    }

    fn step(&mut self, built: &mut Built, step: Step) -> Result<(), String> {
        self.other += 1;
        if self.other > MAX_OTHER {
            return Err(format!("more than {MAX_OTHER} blocks and notes"));
        }
        built.drawing.steps.push(step);
        Ok(())
    }

    /// `Note over A,B: words`, `Note right of A: words`, `Note left of A: words`.
    fn note(&mut self, built: &mut Built, line: &str) -> Result<(), String> {
        let rest = line[4..].trim_start();
        let (place, text) = rest
            .split_once(':')
            .ok_or_else(|| format!("the note “{line}” has no colon"))?;
        let place = place.trim();
        let lower = place.to_ascii_lowercase();
        let (side, names) = if lower.starts_with("over ") {
            (Side::Over, &place[5..])
        } else if lower.starts_with("right of ") {
            (Side::Right, &place[9..])
        } else if lower.starts_with("left of ") {
            (Side::Left, &place[8..])
        } else {
            return Err(format!("the note “{line}” says not where it stands"));
        };
        let mut ends = Vec::new();
        for name in names.split(',') {
            let name = label(name);
            if name.is_empty() {
                return Err(format!("the note “{line}” names no participant"));
            }
            ends.push(built.node(&name, None, "Participant")?);
        }
        if ends.len() > 2 || (ends.len() > 1 && side != Side::Over) {
            return Err(format!(
                "the note “{line}” stands over too many participants"
            ));
        }
        let (from, to) = (ends[0], *ends.last().unwrap_or(&ends[0]));
        self.step(
            built,
            Step::Note {
                from: from.min(to),
                to: from.max(to),
                side,
                text: words(text),
            },
        )
    }

    pub(super) fn finish(self) -> Result<(), String> {
        match self.open.last() {
            Some(kind) => Err(format!("an “{kind}” block is not closed with “end”")),
            None => Ok(()),
        }
    }
}

fn first_word(line: &str) -> String {
    line.split(|c: char| c.is_whitespace())
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// `A->>B: words`, and the participants it names.
fn message(built: &mut Built, line: &str) -> Result<(), String> {
    let (at, sign) = MESSAGES
        .iter()
        .filter_map(|sign| line.find(sign).map(|at| (at, *sign)))
        .min_by_key(|(at, sign)| (*at, std::cmp::Reverse(sign.len())))
        .ok_or_else(|| format!("“{line}” is not understood"))?;
    let link = match sign {
        "->>" | "-)" => Link::default(),
        "-->>" | "--)" => Link {
            line: Line::Dashed,
            ..Link::default()
        },
        "->" => Link {
            head: false,
            ..Link::default()
        },
        "-->" => Link {
            line: Line::Dashed,
            head: false,
            back: false,
        },
        "<<->>" => Link {
            back: true,
            ..Link::default()
        },
        "<<-->>" => Link {
            line: Line::Dashed,
            head: true,
            back: true,
        },
        _ => {
            return Err(format!(
                "the message “{sign}” ends in a cross, which the app does not draw"
            ));
        }
    };
    let from = line[..at].trim();
    let (to, said) = line[at + sign.len()..]
        .split_once(':')
        .ok_or_else(|| format!("the message “{line}” has no colon"))?;
    let to = to.trim().trim_start_matches(['+', '-']).trim();
    if from.is_empty() || to.is_empty() {
        return Err(format!("“{line}” names no participant"));
    }
    let from = built.node(&label(from), None, "Participant")?;
    let to = built.node(&label(to), None, "Participant")?;
    let what = format!("Message {}", built.edges.len() + 1);
    let edge = built.edges.len();
    built.edge(from, to, super::words(said), what)?;
    built.drawing.links.push(link);
    built.drawing.steps.push(Step::Message(edge));
    Ok(())
}
