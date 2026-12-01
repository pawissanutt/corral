//! Rows for Pi's file tools, as `tool-lines-files.ts` words them: `read <path>:<from>-<to> · 27
//! lines` (`20 of 300 lines · more`, `first line too long`), `edit <path> · +2 −2 in 2 hunks`,
//! `write <path> · 40 lines · 1.2 KB`, `grep "<pattern>" in <path> (<glob>) · 35+ matches · 7
//! files` or `no matches`, `find` and `ls` with counts (`no files`, `empty`). File errors read in
//! words (`not found`, `permission denied`, `is a directory`). Opened, a row shows the file text
//! or the rendered diff.

use serde_json::Value;

use crate::model::hue::Hue;
use crate::model::session::{Action, ChangesAction};

use super::tool::{
    Call, CallState, Row, ToolView, View, count_of, diff, plural, rows_of, str_of, text, written,
};

/// Rows a streaming `write` keeps.
const WRITE_TAIL_ROWS: usize = 8;
/// A failed call shows at most this many reason rows.
const REASON_ROWS: usize = 3;

pub(super) fn present(call: &Call<'_>) -> Option<Row> {
    let row = match call.name {
        // The summary names the lines read only when the read was bounded.
        "read" if !range(&call.args).is_empty() => read(call).shows(&["offset", "limit"]),
        "read" => read(call),
        "edit" => edit(call),
        "write" => write(call),
        "grep" => search(call, "grep").shows(&["pattern", "glob"]),
        "find" => search(call, "find").shows(&["pattern", "glob"]),
        "ls" => ls(call),
        _ => return None,
    };
    // The summary names the file; a drawn diff states what an edit or write put in it.
    let changed = row
        .expanded
        .iter()
        .any(|section| matches!(section, super::Section::Diff { .. }));
    let row = row.shows(&["path", "file_path"]);
    Some(match call.name {
        "edit" if changed => {
            row.shows(&["edits", "oldText", "newText", "old_string", "new_string"])
        }
        "write" if changed => row.shows(&["content"]),
        _ => row,
    })
}

fn path_of(call: &Call<'_>) -> String {
    call.arg("path")
        .or_else(|| call.arg("file_path"))
        .map(|path| call.path(path))
        .unwrap_or_default()
}

/// The Changes link of an edit or write row: the tab opened at the file the call names (the
/// tab resolves the path against its list), else the tab alone.
fn changes_at(call: &Call<'_>) -> ToolView {
    match call
        .arg("path")
        .or_else(|| call.arg("file_path"))
        .filter(|path| !path.is_empty())
    {
        Some(path) => ToolView {
            label: "Changes",
            action: Action::Changes(ChangesAction::Open {
                session: call.session.clone(),
                path: path.to_owned(),
            }),
        },
        None => call.view(View::Changes),
    }
}

/// A completed read or write can open the current worktree copy directly. Do not
/// reinterpret absolute paths outside the recorded cwd as worktree-relative paths.
pub(super) fn open_file(raw: &super::tool::Raw<'_>, cx: super::replay::Cx<'_>) -> Option<ToolView> {
    use crate::model::session::FilesAction;
    // A task run's worktree opens in the shared preview at the lines the read names; another
    // session, or a corrald without versioned files, keeps the session Files view.
    let versioned = cx
        .feed
        .capable(corral_protocol::app::VERSIONED_FILES_V1)
        // The transcript memo keys this origin by value; its closed-task fallback walks every
        // detail, which would tie the transcript to all of them.
        .then(|| {
            crate::model::entries::unrecorded(|| {
                crate::model::files::mention::session_origin(cx.feed, cx.id)
            })
        })
        .flatten()
        .and_then(|origin| Some((origin.project, origin.version?)));
    if !matches!(raw.tool, "read" | "write")
        || versioned.is_none() && !cx.feed.capable(corral_protocol::app::SESSION_FILES_V1)
        || !(cx.feed.agents.contains_key(cx.id)
            || cx
                .feed
                .assistants
                .get(cx.id)?
                .build
                .as_ref()
                .is_some_and(|b| !b.here))
    {
        return None;
    }
    let args: Value = serde_json::from_str(raw.arguments).ok()?;
    let raw_path = str_of(&args, "path").or_else(|| str_of(&args, "file_path"))?;
    let path = raw_path.strip_prefix('@').unwrap_or(raw_path);
    // The Files daemon is Linux even when the reading app runs on Windows. Do not
    // guess the host's home, URL decoding or fallback spellings from client paths.
    if path == "~"
        || path.starts_with("~/")
        || path.starts_with("file://")
        || path.contains('\\')
        || path.chars().any(|c| c.is_whitespace() && c != ' ')
    {
        return None;
    }
    let relative = if path.starts_with('/') {
        // Inside the recorded working folder: a build's cwd, or a task run's own worktree.
        let worktree = cx
            .feed
            .agents
            .get(cx.id)
            .and_then(|row| row.run.worktree.to_str());
        let root = cx
            .journal
            .cwd
            .as_deref()
            .or(worktree)?
            .trim_end_matches('/');
        path.strip_prefix(root)?.strip_prefix('/')?
    } else {
        path
    };
    let mut parts = Vec::new();
    for part in relative.split('/') {
        match part {
            "" | "." => (),
            ".." => return None,
            name => parts.push(name),
        }
    }
    if parts.is_empty() {
        return None;
    }
    let path = parts.join("/");
    Some(ToolView {
        label: "View file",
        action: Action::Files(match versioned {
            Some((project, version)) => FilesAction::Preview(crate::model::files::FileTarget::new(
                &project,
                version,
                &path,
                lines(&args),
            )),
            None => FilesAction::Open {
                session: cx.id.clone(),
                path,
                directory: false,
            },
        }),
    })
}

/// The lines a read names by its offset and limit, as its row shows them (`range`).
fn lines(args: &Value) -> Option<(u32, u32)> {
    let offset = count_of(args, "offset");
    let limit = count_of(args, "limit");
    if offset.is_none() && limit.is_none() {
        return None;
    }
    let start = u32::try_from(offset.unwrap_or(1).max(1)).ok()?;
    let end = match limit {
        Some(limit) => start.saturating_add(u32::try_from(limit.max(1)).ok()? - 1),
        None => start,
    };
    Some((start, end))
}

/// A byte count as the file rows say it: `820 B`, `1.2 KB`, `3.4 MB`.
fn size(bytes: usize) -> String {
    let value = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", value / 1024.0)
    } else {
        format!("{:.1} MB", value / 1024.0 / 1024.0)
    }
}

/// A result's text without the tool's trailing `[...]` notice block, and that notice.
fn without_notice(value: &str) -> (&str, Option<&str>) {
    let end = value.trim_end();
    match end.rfind("\n\n[") {
        Some(at) if end.ends_with(']') => (&end[..at], Some(&end[at + 3..end.len() - 1])),
        _ => (value, None),
    }
}

/// A failure: a known file error reads in words with the whole reason below, any other its
/// first line with the rest below.
fn failure(row: Row, text: &str) -> Row {
    let reason: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    let first = reason.first().copied().unwrap_or("failed").trim();
    let short = [
        ("ENOENT", "not found"),
        ("ENOTDIR", "not a directory"),
        ("EISDIR", "is a directory"),
        ("EACCES", "permission denied"),
        ("EPERM", "permission denied"),
        ("EEXIST", "already exists"),
    ]
    .into_iter()
    .find_map(|(code, words)| first.contains(code).then_some(words));
    let skip = usize::from(short.is_none());
    let body = reason
        .iter()
        .skip(skip)
        .take(REASON_ROWS)
        .map(|line| (*line).to_owned())
        .collect();
    let mut row = row.fail(short.unwrap_or(first));
    row.body = body;
    row
}

/// `:12-40` from the read's offset and limit.
fn range(args: &Value) -> String {
    // The same lines View file opens (`lines`), so the row never names others.
    match lines(args) {
        Some((start, end)) if count_of(args, "limit").is_some() => format!(":{start}-{end}"),
        Some((start, _)) => format!(":{start}"),
        None => String::new(),
    }
}

/// `A of n lines · more` from a `Showing lines a-b of n` notice.
fn showing(notice: &str) -> Option<String> {
    let rest = notice.strip_prefix("Showing lines ")?;
    let (span, rest) = rest.split_once(" of ")?;
    let (from, to) = span.split_once('-')?;
    let total: u64 = rest
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()?;
    let shown = to.parse::<u64>().ok()? + 1 - from.parse::<u64>().ok()?;
    Some(format!(
        "{shown} of {} · more",
        plural(total, "line", "lines")
    ))
}

fn read(call: &Call<'_>) -> Row {
    let path = path_of(call);
    let row = Row::new(call, "read").target(format!("{path}{}", range(&call.args)));
    match call.state {
        CallState::Failed => return failure(row, call.text),
        CallState::Done => {}
        _ => return row,
    }
    if call
        .details
        .get("truncation")
        .and_then(|truncation| truncation.get("firstLineExceedsLimit"))
        .and_then(Value::as_bool)
        == Some(true)
    {
        let mut row = row.ok("first line too long");
        row.hue = Hue::Held;
        return row;
    }
    let (body, notice) = without_notice(call.text);
    let mut row = if let Some(lines) = call.lines {
        row.ok(plural(lines, "line", "lines"))
    } else {
        let count = rows_of(body).len() as u64;
        let more = notice.and_then(|notice| {
            let (lines, _) = notice.split_once(" more lines in file")?;
            lines.parse::<u64>().ok()
        });
        let outcome = notice
            .and_then(showing)
            .or_else(|| {
                more.map(|more| format!("{} · {more} more", plural(count, "line", "lines")))
            })
            .unwrap_or_else(|| plural(count, "line", "lines"));
        row.ok(outcome)
    };
    row.expanded.extend(text("file", body));
    row
}

/// `+a −d in n hunks` from a unified patch, or from the display diff.
fn diff_stat(patch: Option<&str>, display: Option<&str>) -> Option<String> {
    let (mut added, mut removed, mut hunks) = (0u64, 0u64, 0u64);
    if let Some(patch) = patch {
        for line in patch.lines() {
            if line.starts_with("@@") {
                hunks += 1;
            } else if line.starts_with('+') && !line.starts_with("+++") {
                added += 1;
            } else if line.starts_with('-') && !line.starts_with("---") {
                removed += 1;
            }
        }
    } else {
        let mut changing = false;
        for line in display?.lines() {
            let change = line.starts_with('+') || line.starts_with('-');
            if change && !changing {
                hunks += 1;
            }
            changing = change;
            if line.starts_with('+') {
                added += 1;
            } else if line.starts_with('-') {
                removed += 1;
            }
        }
    }
    Some(format!(
        "+{added} \u{2212}{removed} in {}",
        plural(hunks, "hunk", "hunks")
    ))
}

fn edit(call: &Call<'_>) -> Row {
    let edits = call
        .args
        .get("edits")
        .and_then(Value::as_array)
        .map_or(1, Vec::len) as u64;
    let mut row = Row::new(call, "edit").target(path_of(call));
    row.view = Some(changes_at(call));
    match call.state {
        CallState::Failed => failure(row, call.text),
        CallState::Done => {
            let patch = str_of(&call.details, "patch");
            let display = str_of(&call.details, "diff");
            if let Some(shown) = display.or(patch).and_then(|body| diff("diff", body)) {
                row.expanded.push(shown);
            }
            match diff_stat(patch, display) {
                Some(stat) => row.ok(stat),
                None => row,
            }
        }
        _ if edits > 1 => row.says(plural(edits, "edit", "edits")),
        _ => row,
    }
}

fn write(call: &Call<'_>) -> Row {
    let content = call.arg("content").unwrap_or_default();
    let all = rows_of(content);
    let stat = format!(
        "{} · {}",
        plural(all.len() as u64, "line", "lines"),
        size(content.len())
    );
    let mut row = Row::new(call, "write").target(path_of(call));
    row.view = Some(changes_at(call));
    match call.state {
        CallState::Failed => failure(row, call.text),
        CallState::Writing | CallState::Running if all.len() >= 2 => {
            row.body = all[all.len().saturating_sub(WRITE_TAIL_ROWS)..]
                .iter()
                .map(|line| (*line).to_owned())
                .collect();
            row.says(stat)
        }
        _ => {
            row.expanded.extend(written("content", content));
            if content.is_empty() {
                row
            } else {
                row.says(stat)
            }
        }
    }
}

/// `n+ things` when the tool stopped at its limit, else the exact count.
fn counted(count: u64, limit: Option<u64>, one: &str, many: &str) -> String {
    match limit {
        Some(limit) => format!("{limit}+ {many}"),
        None => plural(count, one, many),
    }
}

fn scope(call: &Call<'_>) -> String {
    call.arg("path")
        .map(|path| call.path(path))
        .unwrap_or_else(|| ".".to_owned())
}

/// The file of a `path:line: text` match row.
fn matched(row: &str) -> Option<&str> {
    let mut at = 0;
    while let Some(found) = row[at..].find(':') {
        let colon = at + found;
        let rest = &row[colon + 1..];
        let digits = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        if digits > 0 && rest[digits..].starts_with(": ") {
            return Some(&row[..colon]);
        }
        at = colon + 1;
    }
    None
}

fn search(call: &Call<'_>, verb: &'static str) -> Row {
    let pattern = call.arg("pattern").unwrap_or_default();
    let glob = call
        .arg("glob")
        .map(|glob| format!(" ({glob})"))
        .unwrap_or_default();
    let target = match (verb, pattern.is_empty()) {
        (_, true) => format!("in {}{glob}", scope(call)),
        ("grep", false) => format!("\"{pattern}\" in {}{glob}", scope(call)),
        _ => format!("{pattern} in {}{glob}", scope(call)),
    };
    let row = Row::new(call, verb).target(target);
    match call.state {
        CallState::Failed => return failure(row, call.text),
        CallState::Done => {}
        _ => return row,
    }
    let (body, _) = without_notice(call.text);
    let rows = rows_of(body);
    let empty = rows.is_empty()
        || (rows.len() == 1
            && matches!(
                rows[0].trim(),
                "No matches found" | "No files found matching pattern"
            ));
    if empty {
        return row.ok(if verb == "grep" {
            "no matches"
        } else {
            "no files"
        });
    }
    let mut row = if verb == "grep" {
        let limit = count_of(&call.details, "matchLimitReached");
        let mut files: Vec<&str> = Vec::new();
        let mut matches = 0;
        for line in &rows {
            if let Some(file) = matched(line) {
                matches += 1;
                if !files.contains(&file) {
                    files.push(file);
                }
            }
        }
        let mut row = row.ok(format!(
            "{} · {}",
            counted(matches, limit, "match", "matches"),
            plural(files.len() as u64, "file", "files")
        ));
        row.hidden = Some(plural(rows.len() as u64, "line", "lines"));
        row
    } else {
        let limit = count_of(&call.details, "resultLimitReached");
        let count = call.lines.unwrap_or(rows.len() as u64);
        row.ok(counted(count, limit, "file", "files"))
    };
    row.expanded.extend(text("output", &rows.join("\n")));
    row
}

fn ls(call: &Call<'_>) -> Row {
    let row = Row::new(call, "ls").target(scope(call));
    match call.state {
        CallState::Failed => return failure(row, call.text),
        CallState::Done => {}
        _ => return row,
    }
    let (body, _) = without_notice(call.text);
    let rows = rows_of(body);
    if rows.is_empty() || (rows.len() == 1 && rows[0].trim() == "(empty directory)") {
        return row.ok("empty");
    }
    let limit = count_of(&call.details, "entryLimitReached");
    let count = call.lines.unwrap_or(rows.len() as u64);
    let mut row = row.ok(counted(count, limit, "entry", "entries"));
    row.expanded.extend(text("output", &rows.join("\n")));
    row
}
