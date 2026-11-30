use std::{
    io::{self, Read, Write},
    path::Path,
};

use anyhow::{Context, Result};
use clap::Subcommand;
use corral_engine::{
    Engine,
    board_plan::{BoardPlanRefusal, MAX_PLAN_BYTES},
};

use crate::output::Output;

#[derive(Subcommand)]
pub(crate) enum Command {
    /// Validate a JSON plan from stdin and preview worker routing without filing.
    Check,
    /// File a JSON plan from stdin atomically and return its receipt (use --json for the mapping).
    File {
        /// Filing UUID. Retry with the same UUID, exact stdin bytes, and --start setting.
        #[arg(long)]
        id: String,
        /// Put new tasks in Ready instead of Backlog. Does not dispatch directly.
        #[arg(long)]
        start: bool,
    },
}

pub(crate) fn run(root: &Path, command: Command, out: &mut Output<'_>) -> Result<u8> {
    let mut payload = Vec::new();
    io::stdin()
        .lock()
        .take((MAX_PLAN_BYTES + 1) as u64)
        .read_to_end(&mut payload)
        .context("read board plan from stdin")?;
    let result = match command {
        Command::Check => Engine::check_board_plan(root, &payload).and_then(|check| {
            out.value(&check, |out, check| {
                writeln!(out, "Board plan is valid")?;
                if let Some(labels) = &check.routing_labels {
                    crate::routing::write_menu(out, labels)?;
                }
                for task in &check.routes {
                    write!(out, "{}: ", task.key)?;
                    crate::routing::write_route(out, &task.route)?;
                }
                Ok(())
            })
        }),
        Command::File { id, start } => Engine::file_board_plan(root, &id, start, &payload)
            .and_then(|receipt| {
                out.value(&receipt, |out, receipt| {
                    for parent in &receipt.parents {
                        writeln!(out, "{} ({}): board plan parent", parent.id, parent.project)?;
                    }
                    for task in &receipt.tasks {
                        writeln!(
                            out,
                            "{} ({}): {} [{}]",
                            task.id,
                            task.project,
                            task.key,
                            task.status.as_str()
                        )?;
                    }
                    Ok(())
                })
            }),
    };
    match result {
        Ok(()) => Ok(0),
        Err(error) => {
            if let Some(refusal) = error.downcast_ref::<BoardPlanRefusal>() {
                out.value(refusal, |_, refusal| {
                    writeln!(io::stderr().lock(), "refused: {refusal}")
                })?;
                Ok(2)
            } else {
                Err(error)
            }
        }
    }
}
