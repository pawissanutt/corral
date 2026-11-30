use std::{collections::BTreeMap, io::Write, path::Path};

use anyhow::{Context, Result, ensure};
use corral_engine::{Engine, Status, store::BoardTaskSummary};
use serde::Serialize;

use crate::output::Output;

// Kept in step with the Pi client's per-invocation ID and output limits.
const MAX_IDS: usize = 100;
const MAX_JSON_BYTES: usize = 255 * 1024;

#[derive(clap::Args)]
pub(crate) struct Args {
    /// Only read status, for dependencies outside the current session's filed rows.
    #[arg(long)]
    status_only: bool,
    #[arg(required = true, num_args = 1..=MAX_IDS)]
    ids: Vec<String>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Row<'a> {
    Task(&'a BoardTaskSummary),
    Status { id: &'a str, status: Status },
    Error { id: &'a str, error: String },
}

impl<'a> Row<'a> {
    fn id(&self) -> &'a str {
        match self {
            Self::Task(task) => &task.id,
            Self::Status { id, .. } | Self::Error { id, .. } => id,
        }
    }

    fn missing(id: &'a str) -> Self {
        Self::Error {
            id,
            error: format!(
                "refused: task {id} does not exist; use corral list --all to find its ID"
            ),
        }
    }
}

pub(crate) fn run(root: &Path, args: Args, out: &mut Output<'_>) -> Result<()> {
    // IDs allocated by this workspace (or the legacy import) fit a u32. Keep
    // even missing-ID replies small, and bound the total request as well as rows.
    ensure!(
        args.ids.iter().all(|id| {
            id.strip_prefix("T-").is_some_and(|digits| {
                (1..=10).contains(&digits.len()) && digits.bytes().all(|byte| byte.is_ascii_digit())
            })
        }),
        "expected task IDs of the form T-<number>"
    );
    let engine = Engine::open_read_only(root)?;
    let ids = args.ids.iter().map(String::as_str);
    if args.status_only {
        let statuses = engine.store.task_statuses(&ids.clone().collect())?;
        return write_page(
            out,
            ids.map(|id| {
                statuses
                    .get(id)
                    .map_or_else(|| Row::missing(id), |&status| Row::Status { id, status })
            }),
        );
    }
    // A single indexed read replaces every task's full details (runs, attempts,
    // checks, artifacts, route preview). Gate reconciliation is not a board read.
    let tasks = engine
        .store
        .board_tasks_by_ids(&ids.clone().collect::<Vec<_>>())?;
    let by_id: BTreeMap<_, _> = tasks.iter().map(|task| (task.id.as_str(), task)).collect();
    write_page(
        out,
        ids.map(|id| {
            by_id
                .get(id)
                .map_or_else(|| Row::missing(id), |task| Row::Task(task))
        }),
    )
}

fn write_page<'a>(out: &mut Output<'_>, rows: impl Iterator<Item = Row<'a>>) -> Result<()> {
    // Responses cover a nonempty prefix in request order, including explicit
    // errors for missing IDs. The client can request the rest after a byte cap.
    let mut bytes = 2; // JSON array brackets
    let mut page = Vec::new();
    for mut row in rows {
        let mut len = row_len(&row)?;
        if len + 2 > MAX_JSON_BYTES {
            let id = row.id();
            row = Row::Error {
                id,
                error: format!("Board status for {id} exceeds the page byte limit"),
            };
            len = row_len(&row)?;
        }
        let row_bytes = len + usize::from(!page.is_empty()); // comma between rows
        if bytes + row_bytes > MAX_JSON_BYTES {
            break;
        }
        bytes += row_bytes;
        page.push(row);
    }
    out.value(&page, |out, rows| {
        for row in rows {
            match row {
                Row::Task(task) => writeln!(
                    out,
                    "{} [{}]: {}",
                    task.id,
                    task.status.as_str(),
                    task.title
                )?,
                Row::Status { id, status } => writeln!(out, "{id} [{}]", status.as_str())?,
                Row::Error { id, error } => writeln!(out, "{id}: {error}")?,
            }
        }
        Ok(())
    })
}

fn row_len(row: &Row<'_>) -> Result<usize> {
    Ok(serde_json::to_vec(row)
        .context("size board status row")?
        .len())
}
