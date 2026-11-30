//! What an opened tool row shows. First its readable input and output: the presenter's view
//! (a command and its output, a diff, a corral read's fields), else the call's arguments in
//! words and its output, each text and diff bounded to [`PREVIEW_LINES`] until the owner
//! presses Show more output. Then, only on a device that allows raw tool details, a separate
//! Show raw details control; the recorded arguments, call and result are pretty-printed only
//! once it is pressed. Neither control opens with Expand all: each is its own key.

use serde_json::Value;

use super::replay::{Cx, Rest, lines};
use super::tool::{Raw, diff, pretty, text, written};
use super::{Action, Disclosure, MORE_OUTPUT, RAW_DETAILS, Section};

/// Lines of each text or diff a first expansion shows.
pub(super) const PREVIEW_LINES: usize = 40;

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
        || input(raw.arguments).is_some()
}

/// Whether the call has a raw record to show.
fn recorded(raw: &Raw<'_>) -> bool {
    !raw.arguments.trim().is_empty() || raw.call.is_some() || raw.result.is_some()
}

/// The opened row: its readable sections, Show more output when they were bounded, and Show
/// raw details when this device allows them and the row has a record.
pub(super) fn opened(
    expanded: Vec<Section>,
    raw: &Raw<'_>,
    rest: Rest<'_>,
    key: &str,
    cx: Cx<'_>,
) -> (Vec<Section>, Option<Disclosure>, Option<Disclosure>) {
    let mut body = expanded;
    let presented = !body.is_empty();
    if !presented {
        body.extend(input(raw.arguments));
        body.extend(raw.diff.and_then(|patch| diff("diff", patch)));
        body.extend(raw.content.and_then(|content| written("content", content)));
    }
    let shows_output = body
        .iter()
        .any(|section| matches!(section, Section::Text { label, .. } if label == "output"));
    // A presenter that drew its own view of a JSON result (diagnostics, locations, a corral
    // read's fields) leaves that JSON to the raw record.
    let json = matches!(
        raw.output.trim_start().as_bytes().first(),
        Some(b'{' | b'[')
    );
    if !shows_output && !(presented && json) {
        body.extend(text("output", raw.output));
    }
    let whole = pressed(cx, key, MORE_OUTPUT);
    let hidden = if whole { 0 } else { clip(&mut body) };
    let more = (whole || hidden > 0).then(|| Disclosure {
        label: if whole {
            "Show less output".to_owned()
        } else {
            format!("Show more output · {} more", lines(hidden))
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

/// A call's arguments in words, one `name: value` per field (a string as written, anything
/// else as compact JSON), when no presenter said them: none when one single-line string or
/// plain value is all there is, which the row's summary already says.
pub(super) fn input(arguments: &str) -> Option<Section> {
    let Ok(Value::Object(fields)) = serde_json::from_str::<Value>(arguments) else {
        return None;
    };
    let single = |value: &Value| match value {
        Value::String(words) => !words.contains('\n'),
        Value::Object(_) | Value::Array(_) => false,
        _ => true,
    };
    if fields.len() <= 1 && fields.values().all(single) {
        return None;
    }
    let words: Vec<String> = fields
        .iter()
        .map(|(name, value)| match value {
            Value::String(words) if words.contains('\n') => format!("{name}:\n{words}"),
            Value::String(words) => format!("{name}: {words}"),
            value => format!("{name}: {value}"),
        })
        .collect();
    text("input", &words.join("\n"))
}

/// Bounds every text and diff to [`PREVIEW_LINES`] lines; how many lines it held back.
fn clip(body: &mut [Section]) -> usize {
    let mut hidden = 0;
    for section in body {
        match section {
            Section::Text { text, .. } => {
                let count = text.lines().count();
                if count > PREVIEW_LINES
                    && let Some((at, _)) = text.match_indices('\n').nth(PREVIEW_LINES - 1)
                {
                    text.truncate(at);
                    hidden += count - PREVIEW_LINES;
                }
            }
            Section::Diff { hunks, .. } => {
                // A hunk's header is drawn as a row too.
                let mut left = PREVIEW_LINES;
                for hunk in hunks.iter_mut() {
                    left = left.saturating_sub(usize::from(!hunk.header.is_empty()));
                    let kept = hunk.lines.len().min(left);
                    hidden += hunk.lines.len() - kept;
                    hunk.lines.truncate(kept);
                    left -= kept;
                }
                hunks.retain(|hunk| !hunk.lines.is_empty());
            }
            Section::Prose(_) => {}
        }
    }
    hidden
}
