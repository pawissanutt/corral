//! Which config proposals a conversation prepared or checked: the IDs `corral config propose`
//! and `corral config status` printed in a shell call's output. An ID only points at the
//! daemon's proposal; what the owner reviews is always the daemon's own review of it, never the
//! words around the ID.

use std::collections::HashMap;

use corral_protocol::detail::{DetailRef, SessionItem, SessionPage, SessionToolState};

use serde_json::Value;

use crate::model::daemon::Feed;

/// The proposals one conversation's dock lists before `+n older`, newest first.
pub const MAX_SHOWN: usize = 3;
/// The most proposals one conversation keeps reopenable: as many as corrald retains in all,
/// so newer finished ones never push out an older pending one.
pub const MAX_KNOWN: usize = 128;
/// A daemon proposal ID: 32 lowercase hexadecimal digits.
const ID_LEN: usize = 32;

/// The proposal IDs `page` holds, newest first, each once.
pub fn found(page: &SessionPage) -> Vec<String> {
    let items: Vec<&SessionItem> = page.messages.iter().flat_map(|m| &m.items).collect();
    // A live transcript can carry a call and its result as separate records: pair them by ID.
    let commands: HashMap<&str, String> = items
        .iter()
        .filter_map(|item| match item {
            SessionItem::ToolCall {
                call_id,
                name,
                arguments,
                ..
            } if name.eq_ignore_ascii_case("bash") => {
                let args = serde_json::from_str::<Value>(arguments).ok()?;
                Some((call_id.as_str(), args.get("command")?.as_str()?.to_owned()))
            }
            _ => None,
        })
        .collect();
    let mut seen: Vec<String> = Vec::new();
    for item in items {
        let (command, output) = match item {
            SessionItem::ToolCall {
                call_id,
                state: SessionToolState::Done,
                output,
                result,
                ..
            } => (
                commands.get(call_id.as_str()).map(String::as_str),
                output.as_deref().or(result.as_deref()),
            ),
            SessionItem::BashExecution {
                command,
                output,
                exit_code: Some(0),
                ..
            } => (Some(command.as_str()), Some(output.as_str())),
            _ => continue,
        };
        let Some(output) = output.filter(|_| command.is_some_and(proposal_command)) else {
            continue;
        };
        for id in ids(output) {
            seen.retain(|known| *known != id);
            seen.push(id);
        }
    }
    seen.into_iter().rev().collect()
}

/// The proposals the loaded transcript of session scope `scope` holds, newest first.
pub fn in_session(feed: &Feed, scope: &str) -> Vec<String> {
    // A daemon without owner review would refuse every read.
    if !feed.capable(corral_protocol::config::CONFIG_CHANGE_SETS_V1) {
        return Vec::new();
    }
    let head = crate::model::session::transcript::page(feed.detail(&DetailRef::Session {
        id: scope.to_owned(),
    }));
    // The conversation's own scroll back reads older pages into reader windows, apart from the
    // shared page: a proposal named there joins too, newest page first.
    let windows = feed
        .transcript_windows
        .iter()
        .rev()
        .filter(|(_, window)| window.scope == scope)
        .filter_map(|(_, window)| crate::model::session::transcript::page(Some(&window.cache)));
    let mut ids: Vec<String> = Vec::new();
    for page in head.into_iter().chain(windows) {
        for id in found(page) {
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    ids
}

/// Whether the transcript of session scope `scope` has an older page to read, which may name
/// proposals not seen yet (a fresh connection reads only the newest page).
pub fn older_available(feed: &Feed, scope: &str) -> bool {
    feed.detail(&DetailRef::Session {
        id: scope.to_owned(),
    })
    .is_some_and(|cache| {
        !cache.loading && crate::model::session::transcript::older_token(cache).is_some()
    })
}

/// Whether `command` runs `corral[-next] [global flags] config propose` or `config status`
/// as words; `--root` may take its value as the next word.
fn proposal_command(command: &str) -> bool {
    let words: Vec<&str> = command
        .split(|ch: char| ch.is_whitespace() || matches!(ch, ';' | '&' | '|' | '(' | ')'))
        .filter(|word| !word.is_empty())
        .collect();
    (0..words.len()).any(|at| {
        let program = words[at].rsplit('/').next().unwrap_or(words[at]);
        if !matches!(
            program,
            "corral" | "corral-next" | "\"$CORRAL\"" | "$CORRAL"
        ) {
            return false;
        }
        let mut rest = words[at + 1..].iter();
        loop {
            match rest.next() {
                Some(&"--root") => _ = rest.next(),
                Some(flag) if flag.starts_with('-') => {}
                Some(&"config") => {
                    return matches!(rest.next(), Some(&"propose" | &"status"));
                }
                _ => return false,
            }
        }
    })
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
            let word = rest.split(|ch: char| !ch.is_ascii_alphabetic()).next()?;
            (is_id(id) && STATES.contains(&word)).then(|| id.to_owned())
        })
        .collect()
}

/// Whether `id` has the daemon's proposal ID shape.
pub fn is_id(id: &str) -> bool {
    id.len() == ID_LEN && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}
