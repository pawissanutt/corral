//! Which config proposals a conversation prepared or checked: the IDs `corral config propose`
//! and `corral config status` printed in a shell call's output. An ID only points at the
//! daemon's proposal; what the owner reviews is always the daemon's own review of it, never the
//! words around the ID.

use corral_protocol::detail::{DetailRef, SessionItem, SessionPage};

use serde_json::Value;

use crate::model::daemon::Feed;

/// The most proposals one conversation offers in its dock, newest first.
pub const MAX_SHOWN: usize = 3;
/// A daemon proposal ID: 32 lowercase hexadecimal digits.
const ID_LEN: usize = 32;

/// The proposal IDs `page` holds, newest first, each once, at most [`MAX_SHOWN`].
pub fn found(page: &SessionPage) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for item in page.messages.iter().flat_map(|message| &message.items) {
        let (command, output) = match item {
            SessionItem::ToolCall {
                arguments,
                output,
                result,
                ..
            } => (arguments.as_str(), output.as_deref().or(result.as_deref())),
            SessionItem::BashExecution {
                command, output, ..
            } => (command.as_str(), Some(output.as_str())),
            _ => continue,
        };
        let Some(output) = output.filter(|_| proposal_command(command)) else {
            continue;
        };
        for id in ids(output) {
            seen.retain(|known| *known != id);
            seen.push(id);
        }
    }
    seen.into_iter().rev().take(MAX_SHOWN).collect()
}

/// The proposals the loaded transcript of session scope `scope` holds, newest first.
pub fn in_session(feed: &Feed, scope: &str) -> Vec<String> {
    // A daemon without owner review would refuse every read.
    if !feed.capable(corral_protocol::config::CONFIG_CHANGE_SETS_V1) {
        return Vec::new();
    }
    crate::model::session::transcript::page(feed.detail(&DetailRef::Session {
        id: scope.to_owned(),
    }))
    .map(found)
    .unwrap_or_default()
}

fn proposal_command(command: &str) -> bool {
    command.contains("config propose") || command.contains("config status")
}

/// The proposal states `corral config propose` and `config status` report.
const STATES: [&str; 5] = ["pending", "saved", "rejected", "stale", "expired"];

/// The IDs a proposal command reported, in its JSON (`{"id": …, "state": …}`) or human
/// (`<id>: <state>`) form; any other words with an ID-shaped token name nothing.
fn ids(output: &str) -> Vec<String> {
    if let Ok(Value::Object(status)) = serde_json::from_str::<Value>(output.trim()) {
        let id = status.get("id").and_then(Value::as_str);
        let state = status.get("state").and_then(Value::as_str);
        return match (id, state) {
            (Some(id), Some(state)) if is_id(id) && STATES.contains(&state) => vec![id.to_owned()],
            _ => Vec::new(),
        };
    }
    output
        .lines()
        .filter_map(|line| {
            let (id, rest) = line.trim().split_once(": ")?;
            (is_id(id) && STATES.iter().any(|state| rest.starts_with(state))).then(|| id.to_owned())
        })
        .collect()
}

/// Whether `id` has the daemon's proposal ID shape.
pub fn is_id(id: &str) -> bool {
    id.len() == ID_LEN && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}
