//! What an opened tool row shows. First its readable input and output: the presenter's view
//! (a command and its output, a diff, a corral read's fields), else the call's arguments in
//! words and its output, each text and diff bounded to [`PREVIEW_LINES`] lines and
//! [`PREVIEW_BYTES`] bytes until the owner presses Show more output, which also asks for the
//! rest of an item the page holds only a preview of. Then, only on a device that allows raw tool
//! details, a separate Show raw details control; the recorded arguments, call and result are
//! pretty-printed only once it is pressed. Neither control opens with Expand all: each is its
//! own key.

use std::collections::HashSet;

use serde_json::{Map, Value};

use crate::model::review::ParsedHunk;

use super::replay::{Cx, Rest, lines, size};
use super::tool::{Raw, diff, pretty, short_path, text, written};
use super::{Action, Disclosure, MORE_OUTPUT, RAW_DETAILS, Section};

/// Lines of each text or diff a first expansion shows.
pub(super) const PREVIEW_LINES: usize = 40;
/// Bytes of each text or diff a first expansion shows, however few lines they make.
pub(super) const PREVIEW_BYTES: usize = 8 * 1024;

/// Whether the owner pressed the row's own disclosure `suffix`.
fn pressed(cx: Cx<'_>, key: &str, suffix: &str) -> bool {
    cx.ui.expanded.contains(&format!("{key}{suffix}"))
}

/// What the row's presenter drew of the call: its full view's sections, its one-line summary,
/// and whether that view draws the structured result the output's text holds.
pub(super) struct Presented<'a> {
    pub sections: Vec<Section>,
    pub target: &'a str,
    pub replaces_output: bool,
}

/// Whether an opened row would have anything to show, without building it.
pub(super) fn has_body(expanded: &[Section], target: &str, raw: &Raw<'_>, cx: Cx<'_>) -> bool {
    !expanded.is_empty()
        || !raw.output.trim().is_empty()
        || raw.diff.is_some()
        || raw.content.is_some()
        || (cx.ui.raw_tools && recorded(raw))
        || input(raw.arguments, &[], target, cx).is_some()
}

/// Whether the call has a raw record to show.
fn recorded(raw: &Raw<'_>) -> bool {
    !raw.arguments.trim().is_empty() || raw.call.is_some() || raw.result.is_some()
}

/// The complete item's size while the page holds only its preview.
fn pending(rest: Rest<'_>) -> Option<u64> {
    match rest {
        Rest::Missing { bytes, .. } | Rest::Failed { bytes, .. } | Rest::Loading { bytes } => {
            Some(bytes)
        }
        Rest::Whole => None,
    }
}

/// The opened row: its readable sections, Show more output when they were bounded or are a
/// preview, and Show raw details when this device allows them and the row has a record.
pub(super) fn opened(
    presented: Presented<'_>,
    raw: &Raw<'_>,
    rest: Rest<'_>,
    key: &str,
    cx: Cx<'_>,
) -> (Vec<Section>, Option<Disclosure>, Option<Disclosure>) {
    let mut view = presented.sections;
    if view.is_empty() {
        view.extend(raw.diff.and_then(|patch| diff("diff", patch)));
        view.extend(raw.content.and_then(|content| written("content", content)));
    }
    // The arguments neither that view nor the summary says, first.
    let mut body: Vec<Section> = input(raw.arguments, &view, presented.target, cx)
        .into_iter()
        .collect();
    body.extend(view);
    let shows_output = body
        .iter()
        .any(|section| matches!(section, Section::Text { label, .. } if label == "output"));
    // Only a presenter that draws the structured result (diagnostics, locations) leaves its
    // text to the raw record; any other output stays, JSON or not.
    if !shows_output && !presented.replaces_output {
        body.extend(text("output", raw.output));
    }
    let whole = pressed(cx, key, MORE_OUTPUT);
    let held = if whole {
        Held::default()
    } else {
        clip(&mut body)
    };
    let preview = pending(rest);
    let more = (whole || held.any() || preview.is_some()).then(|| Disclosure {
        label: if whole {
            "Show less output".to_owned()
        } else if held.any() {
            format!("Show more output · {} more", held.words())
        } else {
            format!("Show more output · {} in all", size(preview.unwrap_or(0)))
        },
        open: whole,
        action: Action::Expand {
            session: cx.id.clone(),
            key: format!("{key}{MORE_OUTPUT}"),
            fetch: rest.token().map(str::to_owned),
        },
        body: Vec::new(),
    });
    (body, more, raw_details(raw, key, cx))
}

/// Show raw details, on a device that allows it; the record is formatted only once shown.
fn raw_details(raw: &Raw<'_>, key: &str, cx: Cx<'_>) -> Option<Disclosure> {
    if !cx.ui.raw_tools || !recorded(raw) {
        return None;
    }
    let open = pressed(cx, key, RAW_DETAILS);
    let mut body = Vec::new();
    if open {
        body.extend(text("arguments", &pretty(raw.arguments)));
        body.extend(
            raw.call
                .and_then(|call| text("recorded call", &pretty(call))),
        );
        body.extend(
            raw.result
                .and_then(|result| text("recorded result", &pretty(result))),
        );
    }
    Some(Disclosure {
        label: if open {
            "Hide raw details".to_owned()
        } else {
            "Show raw details".to_owned()
        },
        open,
        action: Action::Expand {
            session: cx.id.clone(),
            key: format!("{key}{RAW_DETAILS}"),
            fetch: None,
        },
        body,
    })
}

/// Whether every non-empty line of `words` is a row of the diff `hunks` (a written file's
/// content, an edit's old or new text).
fn in_diff(words: &str, hunks: &[ParsedHunk]) -> bool {
    let rows: HashSet<&str> = hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .map(|line| line.text.trim())
        .collect();
    let mut wanted = words.lines().map(str::trim).filter(|row| !row.is_empty());
    let mut any = false;
    let all = wanted.all(|row| {
        any = true;
        rows.contains(row)
    });
    any && all
}

/// Whether the row already says `value`: a single line its one-line summary `target` holds
/// (a path as given or as the summary shortens it), text a section holds whole, lines a diff
/// shows, or a structured value whose every string is said so. A multi-line value is never
/// said by the summary, which shows only its first line.
fn said(value: &Value, sections: &[Section], target: &str, cwd: Option<&str>) -> bool {
    let target = target.trim();
    match value {
        Value::String(words) => {
            let words = words.trim();
            if words.is_empty() {
                return true;
            }
            let in_summary = !words.contains('\n')
                && !target.is_empty()
                && (target.contains(words) || target.contains(&short_path(words, cwd)));
            in_summary
                || sections.iter().any(|section| match section {
                    Section::Text { text, .. } => text.contains(words),
                    Section::Prose(markdown) => markdown.contains(words),
                    Section::Diff { hunks, .. } => in_diff(words, hunks),
                })
        }
        Value::Array(_) | Value::Object(_) => {
            let mut strings = Vec::new();
            leaves(value, &mut strings);
            !strings.is_empty()
                && strings
                    .iter()
                    .all(|words| said(words, sections, target, cwd))
        }
        Value::Null => true,
        value => !target.is_empty() && target.contains(&value.to_string()),
    }
}

/// The strings anywhere in a structured value (its flags and counts are how, not what).
fn leaves<'a>(value: &'a Value, into: &mut Vec<&'a Value>) {
    match value {
        Value::String(_) => into.push(value),
        Value::Array(items) => items.iter().for_each(|item| leaves(item, into)),
        Value::Object(fields) => fields.values().for_each(|item| leaves(item, into)),
        _ => {}
    }
}

/// A call's arguments in words, one `name: value` per field (a string as written, anything
/// else as compact JSON): the fields neither the row's view `sections` nor its summary
/// `target` says.
pub(super) fn input(
    arguments: &str,
    sections: &[Section],
    target: &str,
    cx: Cx<'_>,
) -> Option<Section> {
    let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(arguments) else {
        return None;
    };
    let cwd = cx.journal.cwd.as_deref();
    let kept: Map<String, Value> = fields
        .into_iter()
        .filter(|(_, value)| !said(value, sections, target, cwd))
        .collect();
    if kept.is_empty() {
        return None;
    }
    let words: Vec<String> = kept
        .iter()
        .map(|(name, value)| match value {
            Value::String(words) if words.contains('\n') => format!("{name}:\n{words}"),
            Value::String(words) => format!("{name}: {words}"),
            value => format!("{name}: {value}"),
        })
        .collect();
    text("input", &words.join("\n"))
}

/// What [`clip`] held back.
#[derive(Default)]
pub(super) struct Held {
    lines: usize,
    bytes: usize,
}

impl Held {
    pub(super) fn any(&self) -> bool {
        self.lines > 0 || self.bytes > 0
    }

    /// `160 lines`, `12 KB`, `3 lines, 9.0 KB`.
    fn words(&self) -> String {
        let mut words = Vec::new();
        if self.lines > 0 {
            words.push(lines(self.lines));
        }
        if self.bytes > 0 {
            words.push(size(self.bytes as u64));
        }
        words.join(", ")
    }
}

/// `text` cut to at most `bytes` bytes on a character boundary; the bytes cut.
fn cut(text: &mut String, bytes: usize) -> usize {
    if text.len() <= bytes {
        return 0;
    }
    let mut at = bytes;
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let cut = text.len() - at;
    text.truncate(at);
    cut
}

/// Bounds every text and diff to [`PREVIEW_LINES`] lines and [`PREVIEW_BYTES`] bytes.
pub(super) fn clip(body: &mut [Section]) -> Held {
    let mut held = Held::default();
    for section in body {
        match section {
            Section::Text { text, .. } => {
                let count = text.lines().count();
                if count > PREVIEW_LINES
                    && let Some((at, _)) = text.match_indices('\n').nth(PREVIEW_LINES - 1)
                {
                    // Through the 40th line's own ending, a blank 40th line and a CRLF whole.
                    text.truncate(at + 1);
                    held.lines += count - PREVIEW_LINES;
                }
                held.bytes += cut(text, PREVIEW_BYTES);
            }
            Section::Diff { hunks, notes, .. } => {
                let mut rows = PREVIEW_LINES;
                let mut bytes = PREVIEW_BYTES;
                // Notes and hunk headers are drawn as rows too.
                let mut kept = 0;
                for note in notes.iter_mut() {
                    if rows == 0 || bytes == 0 {
                        break;
                    }
                    held.bytes += cut(note, bytes);
                    bytes -= note.len();
                    rows -= 1;
                    kept += 1;
                }
                held.lines += notes.len() - kept;
                notes.truncate(kept);
                for hunk in hunks.iter_mut() {
                    held.bytes += cut(&mut hunk.header, bytes);
                    bytes -= hunk.header.len();
                    rows = rows.saturating_sub(usize::from(!hunk.header.is_empty()));
                    let mut kept = 0;
                    for line in &mut hunk.lines {
                        if rows == 0 || bytes == 0 {
                            break;
                        }
                        held.bytes += cut(&mut line.text, bytes);
                        bytes -= line.text.len();
                        rows -= 1;
                        kept += 1;
                    }
                    held.lines += hunk.lines.len() - kept;
                    hunk.lines.truncate(kept);
                }
                hunks.retain(|hunk| !hunk.lines.is_empty());
            }
            Section::Prose(_) => {}
        }
    }
    held
}
