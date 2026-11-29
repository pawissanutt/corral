//! Rows for the tools an external (ACP) agent reports, journaled as `acp_<kind>` calls:
//! `run ls -la · 2 lines`, `edit src/a.rs · 1 file changed`, `read src/a.rs:12`. The verb comes
//! from the tool's kind, the target from its title or first location. Opened, a row shows the
//! changed files as diffs, the locations, the output and the raw input and output.

use serde_json::Value;

use super::replay::first_line;
use super::tool::{
    Call, CallState, Row, count_of, diff, list_of, plural, pretty, rows_of, str_of, text,
};

pub(super) fn present(call: &Call<'_>) -> Option<Row> {
    let suffix = call.name.strip_prefix("acp_")?;
    let kind = field_str(call, "kind").unwrap_or(suffix);
    let title = field_str(call, "title");
    let places = locations(call);
    let diffs = list_of_either(call, "diffs");

    let mut row = Row::new(call, verb(kind)).target(target(call, title, &places));
    row = match call.state {
        CallState::Failed => row.failed_with(call.text),
        CallState::Done if !diffs.is_empty() => {
            row.ok(plural(diffs.len() as u64, "file changed", "files changed"))
        }
        CallState::Done if !call.text.trim().is_empty() => {
            row.ok(plural(rows_of(call.text).len() as u64, "line", "lines"))
        }
        CallState::Done => row.ok("done"),
        _ => row,
    };

    for item in diffs {
        let path = str_of(item, "path").map_or_else(String::new, |path| call.path(path));
        if item.get("omitted").and_then(Value::as_bool) == Some(true) {
            row.expanded
                .extend(text(&path, "change not recorded: too large"));
        } else if let Some(patch) = str_of(item, "patch") {
            row.expanded.extend(diff(&path, patch));
        }
    }
    let files: Vec<String> = places
        .iter()
        .map(|(path, line)| place(path, *line))
        .collect();
    row.expanded.extend(text("files", &files.join("\n")));
    row.expanded.extend(text("output", call.text));
    row.expanded
        .extend(json_field(call, "input").and_then(|json| text("input", &json)));
    row.expanded
        .extend(json_field(call, "output").and_then(|json| text("raw output", &json)));
    Some(row)
}

fn verb(kind: &str) -> &'static str {
    match kind {
        "read" => "read",
        "edit" => "edit",
        "delete" => "delete",
        "move" => "move",
        "search" => "search",
        "execute" => "run",
        "think" => "think",
        "fetch" => "fetch",
        "switch_mode" => "switch mode",
        _ => "tool",
    }
}

/// A field of the result's details, else of the call's arguments.
fn field<'a>(call: &'a Call<'_>, key: &str) -> Option<&'a Value> {
    [&call.details, &call.args]
        .into_iter()
        .filter_map(|source| source.get(key))
        .find(|value| !value.is_null())
}

fn field_str<'a>(call: &'a Call<'_>, key: &str) -> Option<&'a str> {
    [&call.details, &call.args]
        .into_iter()
        .find_map(|source| str_of(source, key))
}

/// The list under `key` from the details, else from the arguments, when it holds anything.
fn list_of_either<'a>(call: &'a Call<'_>, key: &str) -> &'a [Value] {
    [&call.details, &call.args]
        .into_iter()
        .map(|source| list_of(source, key))
        .find(|items| !items.is_empty())
        .unwrap_or_default()
}

/// The locations the tool touched, as given: path and optional line.
fn locations(call: &Call<'_>) -> Vec<(String, Option<u64>)> {
    list_of_either(call, "locations")
        .iter()
        .filter_map(|item| Some((str_of(item, "path")?.to_owned(), count_of(item, "line"))))
        .collect()
}

fn place(path: &str, line: Option<u64>) -> String {
    line.map_or_else(|| path.to_owned(), |line| format!("{path}:{line}"))
}

fn target(call: &Call<'_>, title: Option<&str>, places: &[(String, Option<u64>)]) -> String {
    if let Some(title) = title {
        return first_line(title).0.to_owned();
    }
    places
        .first()
        .map(|(path, line)| place(&call.path(path), *line))
        .unwrap_or_default()
}

/// A recorded JSON field, pretty-printed, unless absent.
fn json_field(call: &Call<'_>, key: &str) -> Option<String> {
    let value = field(call, key)?;
    serde_json::to_string(value).ok().map(|json| pretty(&json))
}
