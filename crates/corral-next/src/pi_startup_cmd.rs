//! JSON-only local transport for the terminal's workspace startup preference.
use std::io::{self, Read, Write};

use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use corral_engine::{
    config::{Job, set},
    pi_startup,
};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::output::Output;

const MAX_REQUEST: u64 = 2048;

#[derive(Subcommand)]
pub(crate) enum Command {
    /// Print the workspace preference and its current revision.
    Read,
    /// Read {"revision":"…","profile":null or "profile-name"} from stdin.
    Write,
    /// List profiles that can run terminal chat.
    List,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WriteRequest {
    revision: String,
    // Missing is a malformed request; only explicit null clears the preference.
    #[serde(deserialize_with = "Deserialize::deserialize")]
    profile: Option<String>,
}

pub(crate) fn run(command: Command, out: &mut Output<'_>) -> Result<()> {
    // No discovery, environment fallback, DB open, or runner selection.
    let root = out.root.context("pi-startup requires an explicit --root")?;
    ensure!(
        !root.as_os_str().is_empty(),
        "pi-startup requires a workspace root"
    );
    let root = root.canonicalize().context("resolve Pi workspace root")?;
    match command {
        Command::Read => respond(out, &pi_startup::read(&root)?),
        Command::Write => {
            let mut bytes = Vec::new();
            io::stdin()
                .lock()
                .take(MAX_REQUEST + 1)
                .read_to_end(&mut bytes)
                .context("read Pi startup request")?;
            ensure!(
                bytes.len() as u64 <= MAX_REQUEST,
                "Pi startup request is too large"
            );
            let request: WriteRequest = serde_json::from_slice(&bytes)
                .map_err(|_| anyhow::anyhow!("invalid Pi startup request"))?;
            respond(
                out,
                &pi_startup::save(&root, &request.revision, request.profile)?,
            )
        }
        Command::List => {
            let config = set::parse(&set::read(&root.join(".corral-next"))?)?;
            let profiles: Vec<_> = config
                .profiles
                .keys()
                .filter_map(|name| config.resolved(name))
                .filter(|resolved| resolved.kind.runs(Job::Chat))
                .map(|resolved| {
                    json!({
                        "name": resolved.name,
                        "model": resolved.profile.model,
                        "effort": resolved.profile.effort,
                        "description": resolved.profile.description,
                    })
                })
                .collect();
            respond(out, &json!({"profiles": profiles}))
        }
    }
}

fn respond(out: &mut Output<'_>, response: &impl Serialize) -> Result<()> {
    serde_json::to_writer(&mut out.stdout, response).context("write Pi startup response")?;
    writeln!(out.stdout).context("finish Pi startup response")
}
