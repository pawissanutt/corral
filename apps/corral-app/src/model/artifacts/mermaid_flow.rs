//! A Mermaid flowchart read into boxes and links: shapes, chains and `&` groups, links one-way,
//! two-way or open in solid, dotted or thick lines with their words, nested `subgraph` groups,
//! and the looks `classDef`, `class`, `:::` and `style` give boxes and groups (only fill, stroke,
//! text colour and dashes, never arbitrary CSS).

use std::collections::BTreeMap;

use super::{Built, label, starts_with_word};
use crate::model::system::lens_drawing::{Group, Line, Link, Look, Rgb, Shape};

/// Groups drawn at most.
pub const MAX_GROUPS: usize = 40;
/// Groups inside groups, at most.
const MAX_DEPTH: usize = 8;

const SKIP: &[&str] = &["linkstyle", "click"];

/// What a flowchart's lines build beside the boxes and links.
#[derive(Default)]
pub(super) struct Flow {
    open: Vec<usize>,
    classes: BTreeMap<String, Look>,
    /// Class names given to a box or a group, by id, in the order given.
    named: BTreeMap<String, Vec<String>>,
    /// `style` statements, by id.
    styled: BTreeMap<String, Look>,
}

impl Flow {
    pub(super) fn line(&mut self, built: &mut Built, line: &str) -> Result<(), String> {
        for statement in split_outside(line, ';') {
            let statement = statement.trim();
            if let Some(to) = statement.strip_prefix("direction ") {
                let to = to.trim();
                if !super::direction(to) {
                    return Err(format!("“{statement}” names no direction"));
                }
                // Every group is laid out the diagram's way; one turned its own way would be
                // drawn in another orientation than written, so it reads as its source instead.
                let way = (matches!(to, "LR" | "RL"), matches!(to, "BT" | "RL"));
                if way != (built.drawing.across, built.drawing.reversed) {
                    return Err(format!(
                        "“{statement}” turns a group another way than the diagram, which is not drawn here"
                    ));
                }
                continue;
            }
            if statement.is_empty() || starts_with_word(statement, SKIP) {
                continue;
            }
            let lower = statement.to_ascii_lowercase();
            if lower == "end" {
                self.open
                    .pop()
                    .ok_or_else(|| "“end” closes no subgraph".to_owned())?;
                continue;
            }
            if let Some(rest) = word_rest(statement, "subgraph") {
                self.subgraph(built, rest)?;
                continue;
            }
            if let Some(rest) = word_rest(statement, "classdef") {
                let (names, tokens) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("“{statement}” defines no style"))?;
                let look = look(tokens);
                for name in names.split(',') {
                    self.classes.insert(name.trim().to_owned(), look);
                }
                continue;
            }
            if let Some(rest) = word_rest(statement, "class") {
                let (ids, name) = rest
                    .rsplit_once(char::is_whitespace)
                    .ok_or_else(|| format!("“{statement}” names no class"))?;
                for id in ids.split(',') {
                    self.name(id.trim(), name.trim());
                }
                continue;
            }
            if let Some(rest) = word_rest(statement, "style") {
                let (id, tokens) = rest
                    .split_once(char::is_whitespace)
                    .ok_or_else(|| format!("“{statement}” gives no style"))?;
                let given = self.styled.entry(id.trim().to_owned()).or_default();
                *given = given.over(look(tokens));
                continue;
            }
            self.statement(built, statement)?;
        }
        Ok(())
    }

    fn name(&mut self, id: &str, class: &str) {
        self.named
            .entry(id.to_owned())
            .or_default()
            .push(class.to_owned());
    }

    /// `subgraph id["words"]`, `subgraph id [words]`, `subgraph "words"`, `subgraph Words here`.
    fn subgraph(&mut self, built: &mut Built, rest: &str) -> Result<(), String> {
        let rest = rest.trim();
        let end = rest
            .char_indices()
            .find(|(_, c)| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '$')))
            .map_or(rest.len(), |(at, _)| at);
        let (id, words) = if end == 0 || rest[end..].trim().is_empty() {
            (label(rest), label(rest))
        } else {
            let mut after = rest[end..].trim_start();
            match shape(&mut after)? {
                Some((_, words)) if after.trim().is_empty() => (rest[..end].to_owned(), words),
                // Words with spaces and no brackets name the group and are its id.
                _ => (label(rest), label(rest)),
            }
        };
        if id.is_empty() {
            return Err("a subgraph without a name".into());
        }
        let groups = &mut built.drawing.groups;
        if groups.len() >= MAX_GROUPS {
            return Err(format!("more than {MAX_GROUPS} subgraphs"));
        }
        if self.open.len() >= MAX_DEPTH {
            return Err(format!("subgraphs nested deeper than {MAX_DEPTH}"));
        }
        if groups.iter().any(|g| g.id == id) {
            return Err(format!("the subgraph “{id}” is opened twice"));
        }
        groups.push(Group {
            id,
            label: words,
            parent: self.open.last().copied(),
            look: Look::default(),
        });
        self.open.push(groups.len() - 1);
        Ok(())
    }

    /// One chain: `A[x] & B --> |words| C -- more --> D`.
    fn statement(&mut self, built: &mut Built, statement: &str) -> Result<(), String> {
        let mut rest = statement;
        let mut left = self.ends(built, &mut rest)?;
        loop {
            rest = rest.trim_start();
            if rest.is_empty() {
                return Ok(());
            }
            let (words, link) =
                arrow(&mut rest)?.ok_or_else(|| format!("“{}” is not understood", rest))?;
            let right = self.ends(built, &mut rest)?;
            for &from in &left {
                for &to in &right {
                    built.edge(from, to, words.clone(), "Link".into())?;
                    built.drawing.links.push(link);
                }
            }
            left = right;
        }
    }

    /// `A & B[x]`: the boxes one end of a link names.
    fn ends(&mut self, built: &mut Built, rest: &mut &str) -> Result<Vec<usize>, String> {
        let mut group = vec![self.node(built, rest)?];
        loop {
            let trimmed = rest.trim_start();
            let Some(after) = trimmed.strip_prefix('&') else {
                return Ok(group);
            };
            *rest = after;
            group.push(self.node(built, rest)?);
        }
    }

    fn node(&mut self, built: &mut Built, rest: &mut &str) -> Result<usize, String> {
        let text = rest.trim_start();
        let mut end = text
            .char_indices()
            .find(|(_, c)| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
            .map_or(text.len(), |(at, _)| at);
        // An id may hold a hyphen, but a link starts with one: keep the hyphens before a letter.
        while text[end..].starts_with('-')
            && text[end + 1..]
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric())
        {
            end += 1;
            end += text[end..]
                .char_indices()
                .find(|(_, c)| !(c.is_alphanumeric() || *c == '_'))
                .map_or(text.len() - end, |(at, _)| at);
        }
        if end == 0 {
            return Err(format!("“{text}” does not start with a node"));
        }
        let id = &text[..end];
        let mut after = &text[end..];
        let shaped = shape(&mut after)?;
        if let Some(class) = after.strip_prefix(":::") {
            // A hyphen joins words of the name (`hot-path`) but `-->` after it is the link.
            let name = class
                .char_indices()
                .find(|&(at, c)| {
                    !(c.is_alphanumeric()
                        || c == '_'
                        || (c == '-'
                            && class[at + 1..]
                                .chars()
                                .next()
                                .is_some_and(char::is_alphanumeric)))
                })
                .map_or(class.len(), |(at, _)| at);
            self.name(id, &class[..name]);
            after = &class[name..];
        }
        *rest = after;
        let (form, words) = match shaped {
            Some((form, words)) => (Some(form), Some(words)),
            None => (None, None),
        };
        let node = built.node(id, words, "Node")?;
        let drawing = &mut built.drawing;
        if drawing.shapes.len() <= node {
            drawing
                .shapes
                .resize(node + 1, (Shape::Box, Look::default()));
            drawing.member.resize(node + 1, None);
        }
        if let Some(form) = form {
            drawing.shapes[node].0 = form;
        }
        // A box belongs to the group it is first named in; one named at the top first and in
        // a group later moves into that group, as Mermaid places it.
        if drawing.member[node].is_none() {
            drawing.member[node] = self.open.last().copied();
        }
        Ok(node)
    }

    /// The looks resolved, once every line is read; an error for what cannot be drawn.
    pub(super) fn finish(self, built: &mut Built) -> Result<(), String> {
        if !self.open.is_empty() {
            return Err("a subgraph is not closed with “end”".into());
        }
        let drawing = &mut built.drawing;
        if let Some(group) = drawing.groups.iter().find(|g| built.ids.contains(&g.id)) {
            return Err(format!(
                "a link to the subgraph “{}” is not drawn here",
                group.id
            ));
        }
        let base = self.classes.get("default").copied().unwrap_or_default();
        let resolve = |id: &str| {
            let mut look = base;
            for name in self.named.get(id).into_iter().flatten() {
                if let Some(class) = self.classes.get(name) {
                    look = look.over(*class);
                }
            }
            match self.styled.get(id) {
                Some(styled) => look.over(*styled),
                None => look,
            }
        };
        for (node, id) in built.ids.iter().enumerate() {
            if let Some(shape) = drawing.shapes.get_mut(node) {
                shape.1 = resolve(id);
            }
        }
        for group in &mut drawing.groups {
            group.look = resolve(&group.id);
        }
        Ok(())
    }
}

/// The rest of `statement` after its first word when that word is `word`, in any case.
fn word_rest<'s>(statement: &'s str, word: &str) -> Option<&'s str> {
    let head = statement.get(..word.len())?;
    let rest = &statement[word.len()..];
    (head.eq_ignore_ascii_case(word) && rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

/// The safe tokens of a style: `fill`, `stroke` and `color` as hex colours, `stroke-dasharray`
/// as dashes. Anything else is left out.
fn look(tokens: &str) -> Look {
    let mut look = Look::default();
    for token in tokens.split(',') {
        let Some((key, value)) = token.split_once(':') else {
            continue;
        };
        let value = value.trim().trim_end_matches(';').trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "fill" => look.fill = hex(value),
            "stroke" => look.stroke = hex(value),
            "color" => look.text = hex(value),
            "stroke-dasharray" => {
                look.dashed = value
                    .split_whitespace()
                    .any(|n| n.parse::<f32>().is_ok_and(|n| n > 0.0))
            }
            _ => {}
        }
    }
    look
}

/// `#rgb` or `#rrggbb`.
fn hex(value: &str) -> Option<Rgb> {
    let digits = value.strip_prefix('#')?;
    let digit = |at: usize| u8::from_str_radix(digits.get(at..at + 1)?, 16).ok();
    match digits.len() {
        3 => Some([digit(0)? * 17, digit(1)? * 17, digit(2)? * 17]),
        6 => {
            let pair = |at: usize| u8::from_str_radix(digits.get(at..at + 2)?, 16).ok();
            Some([pair(0)?, pair(2)?, pair(4)?])
        }
        _ => None,
    }
}

/// `text` split at `separator` where it stands outside brackets and quotes.
pub(super) fn split_outside(text: &str, separator: char) -> Vec<&str> {
    let (mut parts, mut depth, mut quoted, mut start) = (Vec::new(), 0_i32, false, 0);
    for (at, c) in text.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '[' | '(' | '{' if !quoted => depth += 1,
            ']' | ')' | '}' if !quoted => depth -= 1,
            c if c == separator && !quoted && depth <= 0 => {
                parts.push(&text[start..at]);
                start = at + c.len_utf8();
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

/// A box's shape and its words: `[x]`, `(x)`, `{x}`, `((x))`, `[(x)]`, `>x]` and the rest.
fn shape(rest: &mut &str) -> Result<Option<(Shape, String)>, String> {
    let Some(open) = rest
        .chars()
        .next()
        .filter(|c| matches!(c, '[' | '(' | '{' | '>'))
    else {
        return Ok(None);
    };
    let close = match open {
        '[' | '>' => ']',
        '(' => ')',
        _ => '}',
    };
    let (mut depth, mut quoted) = (0_i32, false);
    for (at, c) in rest.char_indices() {
        match c {
            '"' => quoted = !quoted,
            c if c == open && open != '>' && !quoted => depth += 1,
            c if c == close && !quoted => {
                depth -= 1;
                if depth <= 0 {
                    let inner = &rest[open.len_utf8()..at];
                    let first = inner.chars().next();
                    let form = match open {
                        '(' => Shape::Round,
                        '[' if first == Some('(') => Shape::Cylinder,
                        '{' if first != Some('{') => Shape::Diamond,
                        _ => Shape::Box,
                    };
                    let inner = framed(inner, open == '>')?;
                    *rest = &rest[at + 1..];
                    return Ok(Some((form, label(inner))));
                }
            }
            _ => {}
        }
    }
    Err("a node's shape is not closed".into())
}

/// A shape's words inside its inner frame (`(x)` of `[(x)]`, `/x\` of `[/x\]`), which must
/// close as it opened; an asymmetric shape (`>x]`) has none. Words may end in a bracket of
/// their own (`[Run (fast)]`): only an opening frame asks for a closing one.
fn framed(inner: &str, asymmetric: bool) -> Result<&str, String> {
    let opens = inner.len() - inner.trim_start_matches(['[', '(', '{', '/', '\\']).len();
    let mut words = &inner[opens..];
    for open in inner[..opens].chars() {
        let closed = match open {
            '[' => words.strip_suffix(']'),
            '(' => words.strip_suffix(')'),
            '{' => words.strip_suffix('}'),
            _ => words.strip_suffix(['/', '\\']),
        };
        match closed {
            Some(rest) if !asymmetric => words = rest,
            _ => return Err(format!("the shape “{inner}” does not close as it opens")),
        }
    }
    Ok(words)
}

/// The link a run of link characters draws: `-->`, `---`, `<-->`, `-.->`, `-.-`, `==>`, `===`,
/// `<==>`, `<-.->`, of any length. None for a back head alone, which Mermaid does not draw.
fn link(run: &str) -> Option<Link> {
    let (back, rest) = match run.strip_prefix('<') {
        Some(rest) => (true, rest),
        None => (false, run),
    };
    let (head, line) = match rest.strip_suffix('>') {
        Some(line) => (true, line),
        None => (false, rest),
    };
    if back && !head {
        return None;
    }
    // Without a head the line is one longer: `---` against `-->`.
    let least = if head { 2 } else { 3 };
    let all = |c: char| line.chars().count() >= least && line.chars().all(|d| d == c);
    let kind = if all('-') {
        Line::Solid
    } else if all('=') {
        Line::Thick
    } else {
        let dots = line.strip_prefix('-')?.strip_suffix('-')?;
        if dots.is_empty() || !dots.chars().all(|c| c == '.') {
            return None;
        }
        Line::Dashed
    };
    Some(Link {
        line: kind,
        head,
        back,
    })
}

fn not_drawn(link: &str) -> String {
    format!("the link “{link}” is not one the app draws")
}

/// The length of the link characters `text` starts with.
fn link_run(text: &str) -> usize {
    text.find(|c: char| !matches!(c, '-' | '=' | '.' | '<' | '>' | '~'))
        .unwrap_or(text.len())
}

/// A circle or cross head (`--o`, `--x`) right after a link's line: Mermaid reads `A---oB` as
/// a circle-headed link to `B`, never an open link to `oB`.
fn headed(line: &str, after: &str) -> bool {
    line.ends_with(['-', '=']) && after.starts_with(['o', 'x'])
}

/// The link at the start of `rest` and its words (`-->`, `<-->`, `-.->`, `==>`, `---`,
/// `-- x -->`, `-->|x|`); none when no link starts there, an error for one the app would
/// misdraw (circle and cross heads, invisible links).
fn arrow(rest: &mut &str) -> Result<Option<(String, Link)>, String> {
    let text = *rest;
    let run = link_run(text);
    let body = &text[..run];
    if run < 2 || !body.contains(['-', '=', '~']) {
        return Ok(None);
    }
    let mut after = &text[run..];
    if headed(body, after) || body.contains('~') {
        // The head is the character after the line, which need not be one byte.
        let head = after.chars().next().map_or(0, char::len_utf8);
        return Err(not_drawn(&text[..run + head]));
    }
    let mut words = String::new();
    let opener = body.trim_start_matches('<');
    let found;
    // Words inside the link: `-- words -->`, `<-- words -->`, `== words ==>`, `-. words .->`.
    if matches!(opener, "--" | "==" | "-.") && after.starts_with(char::is_whitespace) {
        let at = ["--", "==", ".-"]
            .iter()
            .filter_map(|close| after.find(close))
            .min()
            .ok_or_else(|| not_drawn(body))?;
        let length = link_run(&after[at..]);
        let close = &after[at..at + length];
        let back = if body.starts_with('<') { "<" } else { "" };
        let whole = match opener {
            "-." => format!("{back}-{close}"),
            _ => format!("{back}{}{close}", &opener[..1]),
        };
        let same = close.starts_with(&opener[..1]) || opener == "-.";
        found = link(&whole).filter(|_| same && !headed(close, &after[at + length..]));
        if found.is_none() {
            return Err(not_drawn(&format!("{body} … {close}")));
        }
        words = label(&after[..at]);
        after = &after[at + length..];
    } else {
        found = link(body);
        if found.is_none() {
            return Err(not_drawn(body));
        }
    }
    if let Some(piped) = after.trim_start().strip_prefix('|') {
        let close = piped
            .find('|')
            .ok_or_else(|| "a link's words are not closed".to_owned())?;
        words = label(&piped[..close]);
        after = &piped[close + 1..];
    }
    *rest = after;
    Ok(found.map(|link| (words, link)))
}
