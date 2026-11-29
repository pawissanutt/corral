//! `corral inbox`: explicit handoffs to the owner and the owner's Inbox lists.
use std::io::{self, Write};

use anyhow::Result;
use clap::Subcommand;
use corral_engine::{
    Engine, Op,
    inbox::INBOX_LIST_MAX,
    model::inbox::{InboxItem, InboxView, NewHandoff},
};

use crate::output::Output;

#[derive(Subcommand)]
pub(crate) enum InboxCommand {
    /// Bring a result to the owner's attention without blocking anyone.
    Handoff {
        title: String,
        /// Configured project (defaults to the task's).
        #[arg(short, long)]
        project: Option<String>,
        #[arg(long)]
        task: Option<String>,
        /// What the owner should look at and why.
        #[arg(long)]
        summary: Option<String>,
        /// Canonical artifact reference (`T-12:3`); repeat for several.
        #[arg(long = "artifact", value_name = "REF")]
        artifacts: Vec<String>,
        /// Idempotency key: a retry with the same key and content returns the first item.
        #[arg(long)]
        key: Option<String>,
    },
    /// List To review (default) or History.
    List {
        #[arg(long)]
        history: bool,
        #[arg(short, long)]
        project: Option<String>,
        /// Words that must all match.
        words: Vec<String>,
    },
    /// Mark an item read (or unread); never its outcome.
    Read {
        id: String,
        #[arg(long)]
        unread: bool,
    },
    /// Acknowledge a handoff. Questions are answered through their task.
    Ack { id: String },
}

pub(crate) fn inbox(engine: &Engine, out: &mut Output<'_>, command: InboxCommand) -> Result<()> {
    let op = match command {
        InboxCommand::Handoff {
            title,
            project,
            task,
            summary,
            artifacts,
            key,
        } => Op::InboxHandoff {
            handoff: NewHandoff {
                project,
                task,
                title,
                summary,
                artifacts,
                key,
            },
        },
        InboxCommand::Read { id, unread } => Op::InboxRead { id, read: !unread },
        InboxCommand::Ack { id } => Op::InboxAcknowledge { id },
        InboxCommand::List {
            history,
            project,
            words,
        } => {
            let view = if history {
                InboxView::History
            } else {
                InboxView::ToReview
            };
            let words = words.join(" ");
            let items = engine.store.inbox_items(
                view,
                project.as_deref(),
                (!words.is_empty()).then_some(words.as_str()),
                INBOX_LIST_MAX,
            )?;
            return out.value(&items, |out, items| {
                for item in items {
                    line(out, item)?;
                }
                Ok(())
            });
        }
    };
    let applied = engine.apply(op, false)?;
    out.value(&applied, |out, applied| match &applied.inbox {
        Some(item) => line(out, item),
        None => Ok(()),
    })
}

fn line(out: &mut impl Write, item: &InboxItem) -> io::Result<()> {
    let state = match &item.outcome {
        Some(outcome) => outcome.resolution.as_str(),
        None if item.read.is_none() => "unread",
        None => "to review",
    };
    write!(
        out,
        "{} {} [{}] {} — {}",
        item.id,
        item.kind.as_str(),
        state,
        item.project.as_deref().unwrap_or("-"),
        item.title
    )?;
    if let Some(task) = &item.task {
        write!(out, " ({task})")?;
    }
    writeln!(out)
}
