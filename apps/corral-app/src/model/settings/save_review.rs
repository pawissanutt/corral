//! What Save would send, for the save bar and Review: the changes the draft makes to each file
//! of the set (corral.toml and its `config/*.toml`, `editor/files.rs`) and a line diff of each
//! changed file. A change is one changed key, or one added or removed entry (a profile, a
//! config, a project, a routing rule, an automation, an extension) counted once: the root
//! tables are containers, so an entry added under one is one change however many keys it
//! holds. Rules count once when added or removed; edits count by key. If either file version
//! fails to parse, the file is changed without a count. Each hunk of the diff names the key
//! its first changed line is under (the table headers and the key before it), which Review's
//! Open field shows (`Editor::show_config`).

use serde_json::{Map, Value as Json};

use super::document::{self, Path, Seg};
use super::editor::{Editor, MAIN};

/// Lines of unchanged text kept around each change.
const CONTEXT: usize = 2;
/// Cap for quadratic matching in the line diff and rule counts.
const MAX_CELLS: usize = 4_000_000;

/// How much the draft changes, over every file of the set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Summary {
    /// Changed keys and added or removed entries, over the files that parse.
    pub changes: usize,
    /// Files whose draft text differs from the saved text.
    pub files: usize,
    /// Whether every changed file parsed, so `changes` counts all of them.
    pub counted: bool,
}

impl Summary {
    /// The save bar's words while the draft differs: "3 unsaved changes in 2 files".
    pub fn line(&self) -> String {
        let files = plural(self.files, "file");
        match (self.changes, self.counted) {
            (0, _) if self.files == 0 => "Unsaved edits".into(),
            (0, _) | (_, false) => format!("Unsaved edits in {files}"),
            (n, true) => format!("{} in {files}", plural(n, "unsaved change")),
        }
    }

    /// The terminal's short form: "3 unsaved".
    pub fn short(&self) -> String {
        match self.changes {
            0 => "unsaved edits".into(),
            n => format!("{n} unsaved"),
        }
    }
}

/// `n` and the noun, plural unless one.
pub fn plural(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

/// One changed file of the set: its name, its change count (none when it does not parse) and
/// its hunks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileReview {
    pub name: String,
    pub changes: Option<usize>,
    pub hunks: Vec<Hunk>,
}

impl FileReview {
    /// Lines added and removed, for the file's tab.
    pub fn counts(&self) -> (usize, usize) {
        self.hunks.iter().fold((0, 0), |(add, del), hunk| {
            (add + hunk.added, del + hunk.removed)
        })
    }
}

/// Whether a line of the diff is kept, added or removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Same,
    Added,
    Removed,
}

impl Mark {
    pub fn sign(self) -> &'static str {
        match self {
            Mark::Same => " ",
            Mark::Added => "+",
            Mark::Removed => "-",
        }
    }
}

/// One line of the diff with its 1-based line numbers in the saved and the draft text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub mark: Mark,
    pub text: String,
    pub old: Option<usize>,
    pub new: Option<usize>,
}

/// Changed lines with their context, and the key the first change is under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hunk {
    /// 1-based first lines in the saved and the draft text.
    pub old_start: usize,
    pub new_start: usize,
    pub lines: Vec<Line>,
    pub key: Option<Path>,
    pub added: usize,
    pub removed: usize,
}

impl Hunk {
    /// The hunk's head: "@@ -12 +12 @@".
    pub fn head(&self) -> String {
        format!("@@ -{} +{} @@", self.old_start, self.new_start)
    }
}

/// Every file of the set as (name, saved, draft).
fn files(editor: &Editor) -> Vec<(&str, &str, &str)> {
    let main = editor
        .saved
        .as_deref()
        .map(|saved| (MAIN, saved, editor.draft.as_str()));
    main.into_iter()
        .chain(
            editor
                .files
                .iter()
                .map(|file| (file.name.as_str(), file.saved.as_str(), file.draft.as_str())),
        )
        .collect()
}

/// What the draft changes, over the set.
pub fn summary(editor: &Editor) -> Summary {
    let mut summary = Summary {
        counted: true,
        ..Summary::default()
    };
    for (_, saved, draft) in files(editor) {
        if saved == draft {
            continue;
        }
        summary.files += 1;
        match changes(saved, draft) {
            Some(n) => summary.changes += n,
            None => summary.counted = false,
        }
    }
    summary
}

/// Each changed file with its count and hunks, corral.toml first.
pub fn review(editor: &Editor) -> Vec<FileReview> {
    files(editor)
        .into_iter()
        .filter(|(_, saved, draft)| saved != draft)
        .map(|(name, saved, draft)| FileReview {
            name: name.to_owned(),
            changes: changes(saved, draft),
            hunks: hunks(saved, draft),
        })
        .collect()
}

/// The changes `draft` makes to `saved`, one file's texts; none when either does not parse.
pub fn changes(saved: &str, draft: &str) -> Option<usize> {
    let saved = document::json(&document::parse(saved).ok()?);
    let draft = document::json(&document::parse(draft).ok()?);
    Some(count(
        Some(&Json::Object(saved)),
        Some(&Json::Object(draft)),
        0,
    ))
}

/// Changes between two values `depth` tables down: a root table or array of rules missing
/// on one side is empty (its entries are counted), anything else missing is one change.
fn count(a: Option<&Json>, b: Option<&Json>, depth: usize) -> usize {
    let none = Json::Object(Map::new());
    let (a, b) = match (a, b) {
        (None, Some(b @ Json::Object(_))) if depth == 1 => (Some(&none), Some(b)),
        (Some(a @ Json::Object(_)), None) if depth == 1 => (Some(a), Some(&none)),
        pair => pair,
    };
    match (a, b) {
        (Some(Json::Object(a)), Some(Json::Object(b))) => a
            .keys()
            .chain(b.keys().filter(|key| !a.contains_key(*key)))
            .map(|key| count(a.get(key), b.get(key), depth + 1))
            .sum(),
        (Some(Json::Array(a)), Some(Json::Array(b))) if a.iter().chain(b).any(Json::is_object) => {
            count_rows(a, b, depth + 1)
        }
        (Some(Json::Array(rows)), None) | (None, Some(Json::Array(rows)))
            if rows.iter().any(Json::is_object) =>
        {
            rows.len()
        }
        (a, b) => usize::from(a != b),
    }
}

/// Unchanged rules anchor the comparison. Pair similar rows only within the gaps.
fn count_rows(a: &[Json], b: &[Json], depth: usize) -> usize {
    let anchors = diff_items(a, b).into_iter().filter_map(|op| match op {
        Op::Same(i, j) => Some((i, j)),
        _ => None,
    });
    let (mut i, mut j) = (0, 0);
    let mut total = 0;
    for (end_i, end_j) in anchors.chain(std::iter::once((a.len(), b.len()))) {
        total += count_row_gap(&a[i..end_i], &b[j..end_j], depth);
        (i, j) = (end_i + 1, end_j + 1);
    }
    total
}

fn shared_keys(a: &Json, b: &Json) -> usize {
    match (a.as_object(), b.as_object()) {
        (Some(a), Some(b)) => a
            .iter()
            .filter(|(key, val)| b.get(*key) == Some(*val))
            .count(),
        _ => 0,
    }
}

fn count_row_gap(old: &[Json], new: &[Json], depth: usize) -> usize {
    let (n, m) = (old.len(), new.len());
    if n == 0 || m == 0 {
        return n + m;
    }
    if n.saturating_mul(m) > MAX_CELLS {
        // Keep the linear positional fallback for large gaps, without treating replacements as edits.
        return n.abs_diff(m)
            + old
                .iter()
                .zip(new)
                .map(|(a, b)| {
                    if a == b {
                        0
                    } else if shared_keys(a, b) != 0 {
                        count(Some(a), Some(b), depth)
                    } else {
                        2
                    }
                })
                .sum::<usize>();
    }

    // Maximize the total equal keys across ordered pairs of the two suffixes at (i, j).
    let width = m + 1;
    let mut best = vec![0; (n + 1) * width];
    for (i, a) in old.iter().enumerate().rev() {
        for (j, b) in new.iter().enumerate().rev() {
            let at = i * width + j;
            best[at] = best[at + 1]
                .max(best[at + width])
                .max(shared_keys(a, b) + best[at + width + 1]);
        }
    }

    // Start with whole additions/removals. In a tie take the earliest pair that still
    // achieves the best remaining score; a pair with no shared keys is not an edit.
    let (mut next, mut remaining) = (0, best[0]);
    let mut total = n + m;
    for (i, a) in old.iter().enumerate() {
        if remaining == 0 {
            break;
        }
        for (j, b) in new.iter().enumerate().skip(next) {
            let at = i * width + j;
            if best[at] < remaining {
                break;
            }
            let shared = shared_keys(a, b);
            let suffix = best[at + width + 1];
            if shared != 0 && shared + suffix == remaining {
                total = total - 2 + count(Some(a), Some(b), depth);
                remaining = suffix;
                next = j + 1;
                break;
            }
        }
    }
    total
}

/// One step of the line diff: a kept line (both indices), a removed one (the saved index) or
/// an added one (the draft index).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Same(usize, usize),
    Removed(usize),
    Added(usize),
}

/// The line diff of `a` to `b`: the longest common subsequence of the lines between their
/// common head and tail; a middle too large to match is replaced whole.
pub fn diff(a: &[&str], b: &[&str]) -> Vec<Op> {
    diff_items(a, b)
}

fn diff_items<T: PartialEq>(a: &[T], b: &[T]) -> Vec<Op> {
    let head = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let tail = a[head..]
        .iter()
        .rev()
        .zip(b[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (ma, mb) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    let mut ops: Vec<Op> = (0..head).map(|at| Op::Same(at, at)).collect();
    let (n, m) = (ma.len(), mb.len());
    if n.saturating_mul(m) > MAX_CELLS {
        ops.extend((0..n).map(|at| Op::Removed(head + at)));
        ops.extend((0..m).map(|at| Op::Added(head + at)));
    } else {
        // lcs[i][j]: the common items of ma[i..] and mb[j..].
        let width = m + 1;
        let mut lcs = vec![0u32; (n + 1) * width];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                lcs[i * width + j] = if ma[i] == mb[j] {
                    lcs[(i + 1) * width + j + 1] + 1
                } else {
                    lcs[(i + 1) * width + j].max(lcs[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if ma[i] == mb[j] {
                ops.push(Op::Same(head + i, head + j));
                i += 1;
                j += 1;
            } else if lcs[(i + 1) * width + j] >= lcs[i * width + j + 1] {
                ops.push(Op::Removed(head + i));
                i += 1;
            } else {
                ops.push(Op::Added(head + j));
                j += 1;
            }
        }
        ops.extend((i..n).map(|at| Op::Removed(head + at)));
        ops.extend((j..m).map(|at| Op::Added(head + at)));
    }
    let (sa, sb) = (a.len() - tail, b.len() - tail);
    ops.extend((0..tail).map(|at| Op::Same(sa + at, sb + at)));
    ops
}

/// The hunks of `saved` to `draft`: changes closer than twice the context share one.
pub fn hunks(saved: &str, draft: &str) -> Vec<Hunk> {
    let a: Vec<&str> = saved.lines().collect();
    let b: Vec<&str> = draft.lines().collect();
    let ops = diff(&a, &b);
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for (at, op) in ops.iter().enumerate() {
        if matches!(op, Op::Same(..)) {
            continue;
        }
        match spans.last_mut() {
            Some((_, end)) if at - *end <= 2 * CONTEXT + 1 => *end = at,
            _ => spans.push((at, at)),
        }
    }
    spans
        .into_iter()
        .map(|(start, end)| {
            let shown = &ops[start.saturating_sub(CONTEXT)..(end + CONTEXT + 1).min(ops.len())];
            let lines: Vec<Line> = shown
                .iter()
                .map(|op| match *op {
                    Op::Same(i, j) => Line {
                        mark: Mark::Same,
                        text: a[i].to_owned(),
                        old: Some(i + 1),
                        new: Some(j + 1),
                    },
                    Op::Removed(i) => Line {
                        mark: Mark::Removed,
                        text: a[i].to_owned(),
                        old: Some(i + 1),
                        new: None,
                    },
                    Op::Added(j) => Line {
                        mark: Mark::Added,
                        text: b[j].to_owned(),
                        old: None,
                        new: Some(j + 1),
                    },
                })
                .collect();
            let changed = &ops[start..=end];
            let key = changed
                .iter()
                .find_map(|op| match op {
                    Op::Added(j) => Some(key_at(&b, *j)),
                    _ => None,
                })
                .or_else(|| {
                    changed.iter().find_map(|op| match op {
                        Op::Removed(i) => Some(key_at(&a, *i)),
                        _ => None,
                    })
                })
                .flatten();
            // A hunk of only added lines starts after the saved line before it, as `diff -u`.
            let old_start = lines
                .iter()
                .find_map(|line| line.old)
                .unwrap_or_else(|| shown_before(&ops, start, op_old) + 1);
            let new_start = lines
                .iter()
                .find_map(|line| line.new)
                .unwrap_or_else(|| shown_before(&ops, start, op_new) + 1);
            Hunk {
                old_start,
                new_start,
                added: lines.iter().filter(|l| l.mark == Mark::Added).count(),
                removed: lines.iter().filter(|l| l.mark == Mark::Removed).count(),
                lines,
                key,
            }
        })
        .collect()
}

fn op_old(op: &Op) -> Option<usize> {
    match *op {
        Op::Same(i, _) | Op::Removed(i) => Some(i),
        Op::Added(_) => None,
    }
}

fn op_new(op: &Op) -> Option<usize> {
    match *op {
        Op::Same(_, j) | Op::Added(j) => Some(j),
        Op::Removed(_) => None,
    }
}

/// The 0-based index of the last line on one side before `at`, plus one (0 when none).
fn shown_before(ops: &[Op], at: usize, side: impl Fn(&Op) -> Option<usize>) -> usize {
    ops[..at].iter().rev().find_map(side).map_or(0, |at| at + 1)
}

/// The key line `at` of `lines` is about: a header's table, a key line's key under the table
/// before it, else the nearest key line above it (the start of a multi-line value), else the
/// table it is in.
pub fn key_at(lines: &[&str], at: usize) -> Option<Path> {
    let mut table: Option<Path> = None;
    let mut rows: Vec<(String, usize)> = Vec::new();
    let mut last_key: Option<Path> = None;
    for line in lines.iter().take(at + 1) {
        let line = line.trim();
        if let Some(header) = header(line) {
            let (keys, array) = header;
            let mut path = Path(keys.iter().cloned().map(Seg::Key).collect());
            if array {
                let name = path.to_string();
                let index = match rows.iter_mut().find(|(held, _)| *held == name) {
                    Some((_, count)) => {
                        *count += 1;
                        *count
                    }
                    None => {
                        rows.push((name, 0));
                        0
                    }
                };
                path.0.push(Seg::Index(index));
            }
            table = Some(path);
            last_key = None;
        } else if let Some(keys) = key_line(line) {
            let mut path = table.clone().unwrap_or(Path(Vec::new()));
            path.0.extend(keys.into_iter().map(Seg::Key));
            last_key = Some(path);
        }
    }
    last_key.or(table).filter(|path| !path.0.is_empty())
}

/// A table header's keys and whether it is an array of tables.
fn header(line: &str) -> Option<(Vec<String>, bool)> {
    let (inner, array) = if let Some(rest) = line.strip_prefix("[[") {
        (rest.split("]]").next()?, true)
    } else {
        (line.strip_prefix('[')?.split(']').next()?, false)
    };
    Some((dotted(inner)?, array))
}

/// A `key = value` line's dotted key.
fn key_line(line: &str) -> Option<Vec<String>> {
    if line.starts_with('#') || line.starts_with('[') {
        return None;
    }
    let mut quoted = None;
    for (at, c) in line.char_indices() {
        match (quoted, c) {
            (None, '"' | '\'') => quoted = Some(c),
            (Some(q), c) if c == q => quoted = None,
            (None, '=') => return dotted(&line[..at]),
            _ => {}
        }
    }
    None
}

/// Dotted keys, each bare or quoted.
fn dotted(text: &str) -> Option<Vec<String>> {
    let mut keys = Vec::new();
    let mut current = String::new();
    let mut quoted = None;
    for c in text.chars() {
        match (quoted, c) {
            (None, '"' | '\'') => quoted = Some(c),
            (Some(q), c) if c == q => quoted = None,
            (None, '.') => keys.push(std::mem::take(&mut current)),
            (None, c) if c.is_whitespace() => {}
            (None, c) if !(c.is_ascii_alphanumeric() || c == '_' || c == '-') => return None,
            (_, c) => current.push(c),
        }
    }
    keys.push(current);
    keys.iter().all(|key| !key.is_empty()).then_some(keys)
}

#[cfg(test)]
#[path = "save_review_tests.rs"]
mod tests;
