//! File mentions in prose: repository paths written in words or inline code, with their common
//! line forms (`src/lib.rs:18`, `src/lib.rs:18-24`, `src/lib.rs#L18-L24`), told apart from URLs,
//! host paths and task or artifact citations (`T-12:3`). Finding one reads nothing: the file is
//! resolved only when it is opened, in the project and at the version its text was written
//! against ([`Origin`]); a text that records no version says so and asks before showing today's.

use super::{Ask, FileTarget, Version};

/// The scheme of a mention's link in laid-out Markdown.
pub const SCHEME: &str = "corral-file:";
/// The most mentions one text links.
pub const MAX: usize = 64;

/// Where a text's mentions are resolved: its project and, when the text records one, the
/// version it was written against. None is an unrecorded version, never a guessed one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Origin {
    pub project: String,
    pub version: Option<Version>,
}

impl Origin {
    pub fn new(project: &str, version: Option<Version>) -> Self {
        Origin {
            project: project.to_owned(),
            version,
        }
    }

    /// What the mention opens: the exact path at the recorded version; a bare file name asks
    /// which file it is; an unrecorded version asks first whether to read the current one.
    pub fn target(&self, mention: &Mention) -> FileTarget {
        let (version, ask) = match &self.version {
            None if mention.bare() => (Version::Head, Some(Ask::VersionThenName)),
            None => (Version::Head, Some(Ask::Version)),
            Some(version) => (version.clone(), mention.bare().then_some(Ask::Name)),
        };
        let mut target = FileTarget::new(&self.project, version, &mention.path, mention.lines);
        target.ask = ask;
        target
    }
}

/// Where a task's text (its description, comments) resolves: its project, no version recorded.
pub fn task_origin(feed: &crate::model::daemon::Feed, task: &str) -> Option<Origin> {
    let task = crate::model::tasks::task_at(feed, task)?;
    Some(Origin::new(task.row.task.project.as_deref()?, None))
}

/// Where a session's conversation (`scope`, a child's included) resolves: a task run's own
/// worktree, or the project recorded by a Code or Build session. Those sessions don't record
/// the revision a mention refers to, so ask before showing the project's current version.
pub fn session_origin(feed: &crate::model::daemon::Feed, scope: &str) -> Option<Origin> {
    let session = scope
        .split_once("/child/")
        .map_or(scope, |(session, _)| session);
    if let Some(row) = feed.agents.get(session) {
        let project = task_origin(feed, &row.run.task)?.project;
        return Some(Origin::new(
            &project,
            Some(Version::Worktree(session.to_owned())),
        ));
    }
    let build = feed.assistants.get(session)?.build.as_ref()?;
    let project = build
        .project
        .as_deref()
        .filter(|project| !project.is_empty())?;
    Some(Origin::new(project, None))
}

/// The commit an event recorded with its words: a submission's `sha`, or the `candidate` a
/// bound review verdict names as the revision it reviewed. Nothing else is read as one.
pub fn recorded(detail: &serde_json::Value) -> Option<Version> {
    ["sha", "candidate"].iter().find_map(|key| {
        let sha = detail.get(*key)?.as_str()?;
        (matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| Version::Commit(sha.to_ascii_lowercase()))
    })
}

/// Where an event's words resolve: at the commit it recorded, in the project it recorded that
/// commit in (its own `project`, or for an older bound verdict the loaded submission its
/// `request` names by event sequence, when that Done is of the same commit). A commit whose
/// project is not recorded names no version: the task's project now (`current`) may be another
/// repository, and another submission of the same commit may be in another one, so the words
/// read as not recorded instead.
pub fn recorded_origin(
    feed: &crate::model::daemon::Feed,
    task: &str,
    detail: &serde_json::Value,
    current: Option<&str>,
) -> Option<Origin> {
    let unrecorded = || current.map(|project| Origin::new(project, None));
    let Some(version) = recorded(detail) else {
        return unrecorded();
    };
    let named = |detail: &serde_json::Value| {
        detail
            .get("project")
            .and_then(serde_json::Value::as_str)
            .filter(|project| !project.is_empty())
            .map(str::to_owned)
    };
    let project = named(detail).or_else(|| {
        let Version::Commit(sha) = &version else {
            return None;
        };
        // A bound request is `<submission seq>-<round>-<sha>`.
        let submission: u64 = detail
            .get("request")?
            .as_str()?
            .split('-')
            .next()?
            .parse()
            .ok()?;
        crate::model::work::loaded_task(feed, task)?
            .events
            .iter()
            .find(|event| event.seq == submission && event.kind == corral_types::EventKind::Done)
            .filter(|event| {
                event.detail.get("sha").and_then(serde_json::Value::as_str) == Some(sha.as_str())
            })
            .and_then(|event| named(&event.detail))
    });
    match project {
        Some(project) => Some(Origin::new(&project, Some(version))),
        None => unrecorded(),
    }
}

/// Where a review check's notes resolve: the task's project, at the revision its own verdict
/// event recorded. That event is written in the check's transaction: the same run, round,
/// result and notes, within seconds of it. Exactly one loaded event must match; a verdict past
/// the loaded events, or two alike, leaves the version unrecorded rather than borrowing another
/// round's, the task's or a later run's head.
pub fn check_origin(
    feed: &crate::model::daemon::Feed,
    check: &corral_types::Check,
) -> Option<Origin> {
    // The task may have no project now while its verdict recorded one.
    let current = task_origin(feed, &check.task);
    let run = check.run.as_deref();
    let verdicts: Vec<_> = crate::model::work::loaded_task(feed, &check.task)
        .map(|detail| {
            detail
                .events
                .iter()
                .filter(|event| {
                    event.kind == corral_types::EventKind::Verdict
                        && run.is_some()
                        && event.run.as_deref() == run
                        && event
                            .detail
                            .get("round")
                            .and_then(serde_json::Value::as_u64)
                            == check.round.map(u64::from)
                        && event
                            .detail
                            .get("approve")
                            .and_then(serde_json::Value::as_bool)
                            == Some(check.result == corral_types::CheckResult::Pass)
                        && event
                            .detail
                            .get("notes")
                            .and_then(serde_json::Value::as_str)
                            == check.notes.as_deref()
                        && event.ts.duration_since(check.at).abs()
                            <= jiff::SignedDuration::from_secs(2)
                })
                .collect()
        })
        .unwrap_or_default();
    match verdicts[..] {
        [verdict] => recorded_origin(
            feed,
            &check.task,
            &verdict.detail,
            current.as_ref().map(|origin| origin.project.as_str()),
        ),
        _ => current,
    }
}

/// A file named in prose: its repository-relative path and the lines it points at.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Mention {
    pub path: String,
    pub lines: Option<(u32, u32)>,
    /// Written from the root (`./lib.rs`): that exact path, not any file of its name.
    pub rooted: bool,
}

impl Mention {
    /// A file name without a folder (`lib.rs`): which of the project's files it is, is asked.
    pub fn bare(&self) -> bool {
        !self.rooted && !self.path.contains('/')
    }

    /// Its link in laid-out Markdown.
    pub fn url(&self) -> String {
        let lines = match self.lines {
            Some((start, end)) if start == end => format!("#L{start}"),
            Some((start, end)) => format!("#L{start}-L{end}"),
            None => String::new(),
        };
        let root = if self.rooted && !self.path.contains('/') {
            "./"
        } else {
            ""
        };
        format!("{SCHEME}{root}{}{lines}", self.path)
    }

    /// The mention a link made by [`Mention::url`] names.
    pub fn from_url(url: &str) -> Option<Mention> {
        mention(url.strip_prefix(SCHEME)?)
    }
}

/// File names that are files without an extension.
const NAMED: [&str; 6] = [
    "Makefile",
    "Justfile",
    "justfile",
    "Dockerfile",
    "Containerfile",
    "LICENSE",
];

/// Extensions a bare file name must carry to be read as one, so `e.g.`, `v0.4.0` or a host
/// name in words is not.
const SOURCE: [&str; 40] = [
    "rs", "toml", "md", "ts", "tsx", "js", "jsx", "mjs", "cjs", "json", "jsonl", "py", "yml",
    "yaml", "sh", "lock", "txt", "html", "css", "scss", "go", "c", "h", "cc", "cpp", "hpp", "java",
    "kt", "swift", "svelte", "vue", "sql", "proto", "rb", "lua", "nix", "zig", "ini", "cfg",
    "conf",
];

/// Characters around a word that are punctuation of the sentence, not part of the path.
const OPEN: &[char] = &['(', '[', '{', '<', '"', '\'', '`', '*'];
const CLOSE: &[char] = &[
    ')', ']', '}', '>', '"', '\'', '`', '*', '.', ',', ';', ':', '!', '?',
];

/// Every file mention in `text`, each once, in order, at most [`MAX`].
pub fn mentions_in(text: &str) -> Vec<Mention> {
    let mut found: Vec<Mention> = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || c == ',') {
        if found.len() >= MAX {
            break;
        }
        if let Some(mention) = mention(word)
            && !found.contains(&mention)
        {
            found.push(mention);
        }
    }
    found
}

/// A word as the punctuation before it, the path written, and the punctuation after it.
pub fn core(word: &str) -> (&str, &str, &str) {
    let inner = word.trim_start_matches(OPEN);
    let lead = &word[..word.len() - inner.len()];
    let core = inner.trim_end_matches(CLOSE);
    (lead, core, &inner[core.len()..])
}

/// The mention one word or inline code span is, its sentence punctuation aside.
pub fn mention(word: &str) -> Option<Mention> {
    let (_, word, _) = core(word);
    let rooted = word.starts_with("./");
    let word = word.strip_prefix("./").unwrap_or(word);
    // A URL, an email or host path, an escape or a home folder is not a repository path; a
    // dot folder (`.github/…`) is, a parent (`../`) is not.
    if word.is_empty()
        || word.contains("://")
        || word.starts_with(['/', '~', '-'])
        || word.contains(['@', '\\', '$', '%', '=', '&', '|', '<', '>', '"', '\''])
    {
        return None;
    }
    let (path, lines) = split_lines(word)?;
    let segments: Vec<&str> = path.split('/').collect();
    if segments
        .iter()
        .any(|part| part.is_empty() || *part == "." || *part == ".." || !part.chars().all(valid))
    {
        return None;
    }
    let name = segments.last()?;
    // A folder path with a line (`scripts/install:18`) names a file even without an extension.
    let file = if segments.len() == 1 {
        NAMED.contains(name) || extension(name).is_some_and(|ext| rooted || SOURCE.contains(&ext))
    } else {
        NAMED.contains(name) || extension(name).is_some() || lines.is_some()
    };
    file.then(|| Mention {
        path: path.to_owned(),
        lines,
        rooted,
    })
}

fn valid(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | '+')
}

/// A file name's extension: letters first, at most eight characters, after a non-empty stem.
fn extension(name: &str) -> Option<&str> {
    let (stem, ext) = name.rsplit_once('.')?;
    let stem = stem.trim_start_matches('.');
    (!stem.is_empty()
        && (1..=8).contains(&ext.len())
        && ext.starts_with(|c: char| c.is_ascii_alphabetic())
        && ext.chars().all(|c| c.is_ascii_alphanumeric()))
    .then_some(ext)
}

/// The path and the lines after it: `#L18`, `#L18-L24` (or `-24`), `:18`, `:18-24`, `:18:5`
/// (a column, dropped). Another anchor (`#usage`) names no lines; a `:` suffix that is not a
/// line leaves no mention.
fn split_lines(word: &str) -> Option<(&str, Option<(u32, u32)>)> {
    if let Some((path, anchor)) = word.split_once('#') {
        let lines = anchor.strip_prefix('L').and_then(|anchor| {
            let (start, end) = anchor.split_once('-').unwrap_or((anchor, anchor));
            range(start, end.strip_prefix('L').unwrap_or(end))
        });
        return Some((path, lines));
    }
    let Some((path, rest)) = word.split_once(':') else {
        return Some((word, None));
    };
    let (start, end) = match rest.split_once('-') {
        Some((start, end)) => (start, end),
        // `:18:5` is line 18, column 5; anything else after the line is not a line form.
        None => {
            let line = match rest.split_once(':') {
                Some((line, column)) => {
                    column.parse::<u32>().ok()?;
                    line
                }
                None => rest,
            };
            (line, line)
        }
    };
    Some((path, Some(range(start, end)?)))
}

fn range(start: &str, end: &str) -> Option<(u32, u32)> {
    let (start, end) = (start.parse::<u32>().ok()?, end.parse::<u32>().ok()?);
    (start >= 1 && end >= start).then_some((start, end))
}

#[cfg(test)]
#[path = "mention_tests.rs"]
mod tests;
