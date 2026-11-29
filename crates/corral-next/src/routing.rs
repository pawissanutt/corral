//! `routing`: the workspace routing-label menu and the engine's prediction for a draft.
use std::{
    io::{self, Write},
    path::Path,
};

use anyhow::Result;
use clap::Args;
use corral_engine::{Config, RouteDraft, RoutingMenuEntry, TaskDifficulty, WorkerRoutePreview};

use crate::output::Output;

#[derive(Args)]
pub(crate) struct RoutingArgs {
    /// Preview the route for a draft with this title (the other flags describe it too).
    #[arg(long)]
    title: Option<String>,
    #[arg(short, long)]
    project: Option<String>,
    #[arg(long)]
    kind: Option<String>,
    #[arg(long)]
    size: Option<String>,
    #[arg(long)]
    difficulty: Option<TaskDifficulty>,
    /// Repeat for each label the draft carries.
    #[arg(long = "tag", value_name = "LABEL")]
    tags: Vec<String>,
    /// Saved worker profile override the draft would carry.
    #[arg(long)]
    profile: Option<String>,
}

pub(crate) fn run(root: &Path, args: RoutingArgs, out: &mut Output<'_>) -> Result<u8> {
    let config = Config::load(&root.join(".corral-next/corral.toml"))?;
    let RoutingArgs {
        title,
        project,
        kind,
        size,
        difficulty,
        tags,
        profile,
    } = args;
    let previewed = title.is_some()
        || project.is_some()
        || kind.is_some()
        || size.is_some()
        || difficulty.is_some()
        || !tags.is_empty()
        || profile.is_some();
    let draft = previewed.then(|| RouteDraft {
        title: title.unwrap_or_default(),
        project,
        kind,
        size,
        difficulty,
        tags,
        profile,
    });
    let readback = config.route_readback(draft.as_ref());
    out.value(&readback, |out, readback| {
        match &readback.labels {
            Some(labels) => write_menu(out, labels)?,
            None => writeln!(
                out,
                "Routing labels are not enabled; workers route by kind, title and estimates."
            )?,
        }
        if let Some(route) = &readback.route {
            write_route(out, route)?;
        }
        Ok(())
    })?;
    Ok(0)
}

/// Choose exactly one label by the task's primary acceptance criterion.
pub(crate) fn write_menu(out: &mut impl io::Write, labels: &[RoutingMenuEntry]) -> io::Result<()> {
    writeln!(
        out,
        "Routing labels (tag exactly one, chosen by the primary acceptance criterion):"
    )?;
    for entry in labels {
        write!(out, "  {} — {}", entry.label, entry.description)?;
        if !entry.aliases.is_empty() {
            write!(out, " (aliases: {})", entry.aliases.join(", "))?;
        }
        writeln!(out)?;
    }
    Ok(())
}

/// A prediction for a fresh worker, never a record of an actual run.
pub(crate) fn write_route(out: &mut impl io::Write, route: &WorkerRoutePreview) -> io::Result<()> {
    match route {
        WorkerRoutePreview::Resolved {
            profile,
            label,
            reason,
        } => {
            write!(out, "Predicted worker: {profile}")?;
            if let Some(label) = label {
                write!(out, " (routing label: {label})")?;
            }
            writeln!(out, " — {reason}")
        }
        WorkerRoutePreview::Blocked { reason } => {
            writeln!(out, "Worker routing blocked: {reason}")
        }
    }
}
