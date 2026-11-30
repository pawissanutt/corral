//! What an opened tool row shows. First its readable input and output: the presenter's view
//! (a command and its output, a diff, a corral read's fields), else the call's arguments in
//! words and its output, each text and diff bounded to [`PREVIEW_LINES`] lines and
//! [`PREVIEW_BYTES`] bytes until the owner presses Show more output, which also asks for the
//! rest of an item the page holds only a preview of. Then, only on a device that allows raw tool
//! details, a separate Show raw details control; the recorded arguments, call and result are
//! pretty-printed only once it is pressed. Neither control opens with Expand all: each is its
//! own key.

use serde_json::{Map, Value};

use super::replay::{Cx, Rest, lines, size};
use super::tool::{Raw, diff, pretty, text, written};
use super::{Action, Disclosure, MORE_OUTPUT, RAW_DETAILS, Section};

/// Lines of each text or diff a first expansion shows.
pub(super) const PREVIEW_LINES: usize = 40;
/// Bytes of each text or diff a first expansion shows, however few lines they make.
pub(super) const PREVIEW_BYTES: usize = 8 * 1024;
/// An argument longer than this cannot have been said by the row's one-line summary.
const SAID_IN_SUMMARY: usize = 80;

/// Whether the owner pressed the row's own disclosure `suffix`.
fn pressed(cx: Cx<'_>, key: &str, suffix: &str) -> bool {
    cx.ui.expanded.contains(&format!("{key}{suffix}"))
}

/// Whether an opened row would have anything to show, without building it.
pub(super) fn has_body(expanded: &[Section], raw: &Raw<'_>, cx: Cx<'_>) -> bool {
    !expanded.is_empty()
        || !raw.output.trim().is_empty()
        || raw.diff.is_some()
        || raw.content.is_some()
        || (cx.ui.raw_tools && recorded(raw))
        || input(raw.arguments, &[], "").is_some()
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
    expanded: Vec<Section>,
    target: &str,
    raw: &Raw<'_>,
    rest: Rest<'_>,
    key: &str,
    cx: Cx<'_>,
) -> (Vec<Section>, Option<Disclosure>, Option<Disclosure>) {
    let presented = !expanded.is_empty();
    let mut body = Vec::new();
    // What the presenter's view does not already say of the arguments.
    body.extend(input(raw.arguments, &expanded, target));
    body.extend(expanded);
    if !presented {
        body.extend(raw.diff.and_then(|patch| diff("diff", patch)));
        body.extend(raw.content.and_then(|content| written("content", content)));
    }
    let shows_output = body
        .iter()
        .any(|section| matches!(section, Section::Text { label, .. } if label == "output"));
    // A presenter that drew its own view of a JSON result (diagnostics, locations, a corral
    // read's fields) leaves that JSON to the raw record; any other output stays.
    let replaced = presented && serde_json::from_str::<Value>(raw.output).is_ok();
    if !shows_output && !replaced {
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

/// Whether the row's one-line summary could have said `value` whole.
fn short(value: &Value) -> bool {
    match value {
        Value::String(words) => !words.contains('\n') && words.len() <= SAID_IN_SUMMARY,
        Value::Object(_) | Value::Array(_) => false,
        _ => true,
    }
}

/// Whether the row already says `value`: in its summary `target`, or in a presenter's section.
fn said(value: &Value, sections: &[Section], target: &str) -> bool {
    let words = match value {
        Value::String(words) => words.trim().to_owned(),
        Value::Object(_) | Value::Array(_) => return false,
        value => value.to_string(),
    };
    if words.is_empty() {
        return true;
    }
    // A path the summary shortened still ends as the summary does.
    let target = target.trim();
    (!target.is_empty() && (target.contains(&words) || words.ends_with(target)))
        || sections.iter().any(|section| match section {
            Section::Text { text, .. } => text.contains(&words),
            Section::Prose(markdown) => markdown.contains(&words),
            Section::Diff { .. } => false,
        })
}

/// A call's arguments in words, one `name: value` per field (a string as written, anything
/// else as compact JSON). With no presenter view (`presented` empty), every field unless one
/// short value is all there is, which the row's summary already says; beside a presenter's
/// view, the fields neither it nor the summary `target` says.
pub(super) fn input(arguments: &str, presented: &[Section], target: &str) -> Option<Section> {
    let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(arguments) else {
        return None;
    };
    let kept: Map<String, Value> = if presented.is_empty() {
        if fields.len() <= 1 && fields.values().all(short) {
            return None;
        }
        fields
    } else {
        fields
            .into_iter()
            .filter(|(_, value)| !said(value, presented, target))
            .collect()
    };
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
struct Held {
    lines: usize,
    bytes: usize,
}

impl Held {
    fn any(&self) -> bool {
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
fn clip(body: &mut [Section]) -> Held {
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
                for note in notes.iter_mut() {
                    held.bytes += cut(note, bytes);
                    bytes -= note.len();
                }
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
