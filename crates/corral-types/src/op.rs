use std::{fmt, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    ArtifactKind, DocumentOp, NewTask, Priority, Status, TaskEdit, Usage, UsageToken,
    inbox::NewHandoff,
    placement::{NewPlacement, PlacementDecision, PlacementDestination},
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    New {
        task: NewTask,
    },
    LensDraft {
        project: String,
        kind: String,
        about: String,
        #[serde(default)]
        ready: bool,
    },
    LensRepair {
        project: String,
        id: String,
        #[serde(default)]
        ready: bool,
    },
    Edit {
        id: String,
        edit: TaskEdit,
    },
    Comment {
        id: String,
        text: String,
    },
    Move {
        id: String,
        status: Status,
    },
    Dispatch {
        id: String,
        profile: Option<String>,
        /// Exact native mode ID for this dispatch, never a shell argument.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        acp_mode: Option<String>,
        base: Option<String>,
    },
    Reply {
        id: String,
        text: String,
        /// Answer exactly this block (its `blocked` event's sequence number): refused before
        /// anything is sent once that block is answered or replaced. Without it, an ordinary
        /// message to the worker.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        block: Option<u64>,
    },
    Stop {
        id: String,
    },
    Retry {
        id: String,
        profile: Option<String>,
        fresh: bool,
        note: Option<String>,
    },
    Done {
        id: String,
        summary: String,
    },
    Gate {
        id: String,
    },
    CancelGate {
        id: String,
        attempt: String,
    },
    Review {
        id: String,
        profile: Option<String>,
    },
    Verdict {
        id: String,
        approve: bool,
        notes: Option<String>,
    },
    Changes {
        id: String,
        text: String,
    },
    Approve {
        id: String,
        onto: Option<String>,
    },
    Drop {
        id: String,
    },
    Reopen {
        id: String,
    },
    ArtifactAdd {
        id: String,
        path: PathBuf,
        kind: ArtifactKind,
        title: Option<String>,
    },
    UsageAdd {
        usage: Usage,
    },
    /// Owner curation of a project's Insight › Documents tree.
    Document(DocumentOp),
    /// Bring something to the owner's attention without blocking anyone.
    InboxHandoff {
        handoff: NewHandoff,
    },
    /// Mark an Inbox item read or unread; never its outcome.
    InboxRead {
        id: String,
        #[serde(default = "read_default")]
        read: bool,
    },
    /// Acknowledge a handoff. A question is answered through its task instead.
    InboxAcknowledge {
        id: String,
    },
    /// Suggest a placement without mutating Documents.
    InboxProposePlacement {
        proposal: NewPlacement,
    },
    /// An owner decision on one exact placement, as reviewed.
    InboxDecidePlacement {
        id: String,
        decision: PlacementDecision,
    },
    Sync,
}

const fn read_default() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Next {
    pub op: Op,
    pub force: bool,
}

impl Next {
    pub const fn run(op: Op) -> Self {
        Self { op, force: false }
    }

    pub const fn force(op: Op) -> Self {
        Self { op, force: true }
    }

    /// Display the CLI equivalent; editor-only and wire-only data stays in `op`.
    pub fn command(&self) -> String {
        self.to_string()
    }

    /// Render a command for the program name or path used by the caller.
    pub fn command_with_program(&self, program: &str) -> String {
        self.command_with_args(program, &[])
    }

    /// Render a command with global arguments such as an explicit workspace root.
    pub fn command_with_args(&self, program: &str, args: &[&str]) -> String {
        fmt::from_fn(|f| self.fmt_command(f, program, args)).to_string()
    }
}

impl fmt::Display for Next {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.fmt_command(f, "corral", &[])
    }
}

impl Next {
    fn fmt_command(&self, f: &mut fmt::Formatter<'_>, program: &str, args: &[&str]) -> fmt::Result {
        shell_word(f, program)?;
        positionals(f, args)?;
        f.write_str(" ")?;
        match &self.op {
            Op::New { task } => invocation(f, "new", &[&task.title], |f| {
                optional(f, "-p", task.project.as_deref())?;
                match task.status {
                    Status::Idea => f.write_str(" --idea")?,
                    Status::Ready => f.write_str(" --ready")?,
                    _ => (),
                }
                if task.priority != Priority::P2 {
                    option(f, "--priority", task.priority.as_str())?;
                }
                optional(f, "--kind", task.kind.as_deref())?;
                optional(f, "--size", task.size.as_deref())?;
                optional(
                    f,
                    "--difficulty",
                    task.difficulty.map(|value| value.as_str()),
                )?;
                for tag in &task.tags {
                    option(f, "--tag", tag)?;
                }
                optional(f, "--base", task.base.as_deref())?;
                optional(f, "--parent", task.parent.as_deref())?;
                if let Some((first, rest)) = task.depends_on.split_first() {
                    option(f, "--depends-on", first)?;
                    for dependency in rest {
                        f.write_str(",")?;
                        shell_word(f, dependency)?;
                    }
                }
                Ok(())
            }),
            Op::LensDraft {
                project,
                kind,
                about,
                ready,
            } => invocation(f, "lens draft", &[project], |f| {
                option(f, "--kind", kind)?;
                option(f, "--about", about)?;
                flag(f, " --ready", *ready)
            }),
            Op::LensRepair { project, id, ready } => {
                invocation(f, "lens repair", &[project, id], |f| {
                    flag(f, " --ready", *ready)
                })
            }
            Op::Edit { id, edit } => invocation(f, "edit", &[id], |f| {
                if let Some(size) = &edit.size {
                    option(f, "--size", size.as_deref().unwrap_or(""))?;
                }
                if let Some(difficulty) = edit.difficulty {
                    option(
                        f,
                        "--difficulty",
                        difficulty.map_or("", |value| value.as_str()),
                    )?;
                }
                if let Some(tags) = &edit.tags {
                    flag(f, " --clear-tags", tags.is_empty())?;
                    for tag in tags {
                        option(f, "--tag", tag)?;
                    }
                }
                if let Some(profile) = &edit.profile {
                    option(f, "--profile", profile.as_deref().unwrap_or(""))?;
                }
                if let Some(base) = &edit.base {
                    option(f, "--base", base.as_deref().unwrap_or(""))?;
                }
                Ok(())
            }),
            Op::Comment { id, text } => plain(f, "comment", &[id, text]),
            Op::Move { id, status } => invocation(f, "move", &[id, status.as_str()], |f| {
                flag(f, " --force", self.force)
            }),
            Op::Dispatch {
                id,
                profile,
                acp_mode,
                base,
            } => invocation(f, "dispatch", &[id], |f| {
                optional(f, "--profile", profile.as_deref())?;
                optional(f, "--acp-mode", acp_mode.as_deref())?;
                optional(f, "--base", base.as_deref())?;
                flag(f, " --force", self.force)
            }),
            Op::Reply { id, text, block } => invocation(f, "reply", &[id, text], |f| {
                optional(f, "--block", block.map(|seq| seq.to_string()).as_deref())
            }),
            Op::Stop { id } => plain(f, "stop", &[id]),
            Op::Retry {
                id,
                profile,
                fresh,
                note,
            } => invocation(f, "retry", &[id], |f| {
                optional(f, "--profile", profile.as_deref())?;
                flag(f, " --fresh", *fresh)?;
                optional(f, "--note", note.as_deref())
            }),
            Op::Done { id, summary } => {
                invocation(f, "done", &[id], |f| option(f, "--summary", summary))
            }
            Op::Gate { id } => plain(f, "gate", &[id]),
            Op::CancelGate { id, attempt } => plain(f, "cancel-gate", &[id, attempt]),
            Op::Review { id, profile } => invocation(f, "review", &[id], |f| {
                optional(f, "--profile", profile.as_deref())
            }),
            Op::Verdict { id, approve, notes } => invocation(
                f,
                "verdict",
                &[id, if *approve { "approve" } else { "changes" }],
                |f| optional(f, "--notes", notes.as_deref()),
            ),
            Op::Changes { id, text } => plain(f, "changes", &[id, text]),
            Op::Approve { id, onto } => invocation(f, "approve", &[id], |f| {
                optional(f, "--onto", onto.as_deref())?;
                flag(f, " --force", self.force)
            }),
            Op::Drop { id } => plain(f, "drop", &[id]),
            Op::Reopen { id } => plain(f, "reopen", &[id]),
            Op::ArtifactAdd {
                id,
                path,
                kind,
                title,
            } => invocation(f, "artifact add", &[id, &path.to_string_lossy()], |f| {
                option(f, "--kind", kind.as_str())?;
                optional(f, "--title", title.as_deref())
            }),
            Op::UsageAdd { usage } => {
                f.write_str("usage add")?;
                option(f, "--model", &usage.model)?;
                optional(f, "--task", usage.task.as_deref())?;
                optional(f, "--run", usage.run.as_deref())?;
                for (name, token) in [
                    ("--input", UsageToken::Input),
                    ("--output", UsageToken::Output),
                    ("--cache-read", UsageToken::CacheRead),
                    ("--cache-write", UsageToken::CacheWrite),
                ] {
                    if let Some(count) = usage.token_count(token) {
                        write!(f, " {name} {count}")?;
                    }
                }
                if let Some(usd) = usage.usd {
                    let separator = if usd.is_sign_negative() { '=' } else { ' ' };
                    write!(f, " --usd{separator}{usd}")?;
                }
                optional(f, "--billing", usage.billing.as_deref())
            }
            Op::Document(op) => fmt_document(f, op),
            Op::InboxHandoff { handoff } => {
                invocation(f, "inbox handoff", &[&handoff.title], |f| {
                    optional(f, "-p", handoff.project.as_deref())?;
                    optional(f, "--task", handoff.task.as_deref())?;
                    optional(f, "--summary", handoff.summary.as_deref())?;
                    for artifact in &handoff.artifacts {
                        option(f, "--artifact", artifact)?;
                    }
                    optional(f, "--key", handoff.key.as_deref())
                })
            }
            Op::InboxRead { id, read } => {
                invocation(f, "inbox read", &[id], |f| flag(f, " --unread", !*read))
            }
            Op::InboxAcknowledge { id } => plain(f, "inbox ack", &[id]),
            Op::InboxProposePlacement { proposal } => {
                invocation(f, "inbox propose", &[&proposal.title], |f| {
                    option(f, "-p", &proposal.project)?;
                    option(f, "--artifact", &proposal.artifact)?;
                    option(f, "--reason", &proposal.reason)?;
                    match &proposal.destination {
                        PlacementDestination::Create { folder, new_folder } => {
                            optional(f, "--folder", folder.as_deref())?;
                            optional(f, "--new-folder", new_folder.as_deref())
                        }
                        PlacementDestination::Update { document, revision } => {
                            option(f, "--document", document)?;
                            write!(f, " --revision {revision}")
                        }
                    }
                })
            }
            Op::InboxDecidePlacement { id, .. } => write!(f, "(Activity › Inbox: decide {id})"),
            Op::Sync => f.write_str("sync"),
        }
    }
}

fn fmt_document(f: &mut fmt::Formatter<'_>, op: &DocumentOp) -> fmt::Result {
    let links = |f: &mut fmt::Formatter<'_>, links: &crate::DocumentLinks| {
        for task in &links.tasks {
            option(f, "--task", task)?;
        }
        for evidence in &links.evidence {
            option(f, "--evidence", evidence)?;
        }
        for lens in &links.lenses {
            option(f, "--lens", lens)?;
        }
        Ok(())
    };
    match op {
        DocumentOp::FolderCreate {
            project,
            parent,
            name,
        } => invocation(f, "doc folder create", &[project, name], |f| {
            optional(f, "--parent", parent.as_deref())
        }),
        DocumentOp::FolderRename {
            project,
            folder,
            name,
        } => plain(f, "doc folder rename", &[project, folder, name]),
        DocumentOp::FolderMove {
            project,
            folder,
            parent,
        } => invocation(f, "doc folder move", &[project, folder], |f| {
            optional(f, "--parent", parent.as_deref())
        }),
        DocumentOp::Publish {
            project,
            folder,
            title,
            doc_type,
            artifact,
            description,
            links: related,
        } => invocation(f, "doc publish", &[project, artifact], |f| {
            option(f, "--title", title)?;
            option(f, "--type", doc_type)?;
            optional(f, "--folder", folder.as_deref())?;
            optional(f, "--description", description.as_deref())?;
            links(f, related)
        }),
        DocumentOp::Revise {
            project,
            document,
            artifact,
            note,
            base,
            links: related,
        } => invocation(f, "doc revise", &[project, document, artifact], |f| {
            optional(f, "--note", note.as_deref())?;
            if let Some(base) = base {
                write!(f, " --base {base}")?;
            }
            links(f, related)
        }),
        DocumentOp::Move {
            project,
            document,
            folder,
        } => invocation(f, "doc move", &[project, document], |f| {
            optional(f, "--folder", folder.as_deref())
        }),
        DocumentOp::Rename {
            project,
            document,
            title,
            doc_type,
            description,
        } => invocation(f, "doc rename", &[project, document], |f| {
            optional(f, "--title", title.as_deref())?;
            optional(f, "--type", doc_type.as_deref())?;
            optional(f, "--description", description.as_deref())
        }),
    }
}

fn plain(f: &mut fmt::Formatter<'_>, verb: &str, operands: &[&str]) -> fmt::Result {
    invocation(f, verb, operands, |_| Ok(()))
}

fn invocation(
    f: &mut fmt::Formatter<'_>,
    verb: &str,
    operands: &[&str],
    options: impl FnOnce(&mut fmt::Formatter<'_>) -> fmt::Result,
) -> fmt::Result {
    f.write_str(verb)?;
    if operands.iter().any(|value| value.starts_with('-')) {
        options(f)?;
        f.write_str(" --")?;
        positionals(f, operands)
    } else {
        positionals(f, operands)?;
        options(f)
    }
}

fn positionals(f: &mut fmt::Formatter<'_>, values: &[&str]) -> fmt::Result {
    for value in values {
        f.write_str(" ")?;
        shell_word(f, value)?;
    }
    Ok(())
}

fn optional(f: &mut fmt::Formatter<'_>, name: &str, value: Option<&str>) -> fmt::Result {
    match value {
        Some(value) => option(f, name, value),
        None => Ok(()),
    }
}

fn option(f: &mut fmt::Formatter<'_>, name: &str, value: &str) -> fmt::Result {
    let separator = if value.starts_with('-') { '=' } else { ' ' };
    write!(f, " {name}{separator}")?;
    shell_word(f, value)
}

fn flag(f: &mut fmt::Formatter<'_>, flag: &str, enabled: bool) -> fmt::Result {
    if enabled { f.write_str(flag) } else { Ok(()) }
}

fn shell_word(f: &mut fmt::Formatter<'_>, value: &str) -> fmt::Result {
    if !value.is_empty()
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'_' | b'-' | b'.' | b'/' | b':' | b'@' | b'%' | b'+' | b'=' | b','
                )
        })
    {
        return f.write_str(value);
    }
    f.write_str("'")?;
    for (index, piece) in value.split('\'').enumerate() {
        if index != 0 {
            f.write_str("'\\''")?;
        }
        f.write_str(piece)?;
    }
    f.write_str("'")
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Refusal {
    pub reason: String,
    pub next: Vec<Next>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problems: Option<Vec<ConfigProblem>>,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)?;
        for next in &self.next {
            write!(f, "\nnext: {next}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Refusal {}

/// One config-check diagnostic. Source locations, when available, are 1-based.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigProblem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<usize>,
}

impl fmt::Display for ConfigProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(file) = &self.file {
            write!(f, "{file}: ")?;
        }
        if let Some(key) = &self.key {
            write!(f, "{key}: ")?;
        }
        if let (Some(line), Some(column)) = (self.line, self.column) {
            write!(f, "line {line}, column {column}: ")?;
        }
        f.write_str(&self.message)
    }
}

impl std::error::Error for ConfigProblem {}

#[cfg(test)]
#[path = "op_tests.rs"]
mod tests;
