//! The CLI can prepare and read proposals, but never review or decide them.
use std::{
    fs::OpenOptions,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use anyhow::Result;
use clap::Subcommand;
use corral_engine::{Actor, Engine, actor_from_env};
use corral_protocol::config::{
    CHANGE_SET_MAX_EDIT_BYTES, CHANGE_SET_MAX_EDITS, CHANGE_SET_VERSION, CONFIG_CHANGE_CATALOG,
    CONFIG_CHANGE_PREPARE, CONFIG_CHANGE_STATUS, ChangeCatalogRequest, ProposalState,
    ProposalStatus, ProposalTarget,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[cfg(unix)]
mod socket;

const FILE_MAX: usize = 64 * 1024;

#[derive(Subcommand)]
pub(crate) enum Command {
    /// List proposal fields from the daemon, or describe one dotted key.
    Describe { key: Option<String> },
    /// Submit a scratch JSON change set for owner review; do not wait for a decision.
    ///
    /// Example file: {"submission":"unique-token","change_set":{"version":1,"edits":[{"field":"limits.running","value":5}]}}
    /// Use `config describe` for eligible fields. Keep the token and edits unchanged to
    /// recover the same proposal after an interrupted submission.
    Propose {
        /// JSON object with a unique submission token and a change_set (version and edits).
        #[arg(long, value_name = "FILE")]
        file: PathBuf,
    },
    /// Read a proposal state or saved receipt by ID.
    Status { id: String },
}

#[derive(Debug, Serialize)]
struct Failure {
    state: &'static str,
    message: String,
}

type ProposalResult<T> = std::result::Result<T, Failure>;

impl Failure {
    fn new(state: &'static str, message: impl Into<String>) -> Self {
        Self {
            state,
            message: message.into(),
        }
    }

    fn invalid(message: &'static str) -> Self {
        Self::new("invalid", message)
    }

    fn unsupported() -> Self {
        Self::new(
            "unsupported",
            "This workspace daemon does not support config change sets v1; update the daemon and CLI.",
        )
    }
}

// Keep catalog keys and edit bodies open to additions under v1. The daemon is
// the authority on which fields exist, their types, and whether an edit is valid.
#[derive(Serialize, Deserialize)]
struct Catalog {
    version: u8,
    max_edits: usize,
    max_edit_bytes: usize,
    max_instructions_bytes: usize,
    fields: Vec<CatalogField>,
}

#[derive(Serialize, Deserialize)]
struct CatalogField {
    field: String,
    operations: Vec<String>,
    description: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Submission {
    submission: String,
    change_set: ChangeSet,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChangeSet {
    version: u8,
    edits: Vec<serde_json::Map<String, Value>>,
}

pub(crate) fn run(cwd: &Path, command: Command, out: &mut crate::output::Output<'_>) -> Result<u8> {
    let root = workspace(cwd, out.root);
    match command {
        Command::Describe { key } => present(
            out,
            root.and_then(|root| describe(&root, key)),
            |out, catalog| {
                writeln!(
                    out,
                    "Config change sets v{} (up to {} edits, {} edit bytes, {} instruction bytes)",
                    catalog.version,
                    catalog.max_edits,
                    catalog.max_edit_bytes,
                    catalog.max_instructions_bytes
                )?;
                for field in &catalog.fields {
                    writeln!(
                        out,
                        "  {} [{}]: {}",
                        field.field,
                        field.operations.join(", "),
                        field.description
                    )?;
                }
                Ok(())
            },
        ),
        Command::Propose { file } => present(
            out,
            root.and_then(|root| {
                let request = read_submission(&file)?;
                call(&root, CONFIG_CHANGE_PREPARE, request).and_then(check_receipt)
            }),
            status_lines,
        ),
        Command::Status { id } => present(
            out,
            root.and_then(|root| {
                if id.len() != 32 || !id.bytes().all(|byte| b"0123456789abcdef".contains(&byte)) {
                    return Err(Failure::invalid(
                        "Expected a 32-character lowercase hexadecimal proposal ID.",
                    ));
                }
                let target = ProposalTarget { id };
                let status = check_receipt(call(&root, CONFIG_CHANGE_STATUS, &target)?)?;
                if status.id != target.id {
                    return Err(Failure::new(
                        "unavailable",
                        "The daemon returned a different proposal ID.",
                    ));
                }
                Ok(status)
            }),
            status_lines,
        ),
    }
}

fn present<T: Serialize>(
    out: &mut crate::output::Output<'_>,
    result: ProposalResult<T>,
    human: impl FnOnce(&mut std::io::StdoutLock<'static>, &T) -> std::io::Result<()>,
) -> Result<u8> {
    match result {
        Ok(result) => {
            out.value(&result, human)?;
            Ok(0)
        }
        Err(failure) => {
            out.value(&failure, |out, value| {
                writeln!(out, "{}: {}", value.state, value.message)
            })?;
            Ok(2)
        }
    }
}

fn workspace(cwd: &Path, explicit: Option<&Path>) -> ProposalResult<PathBuf> {
    let resolve = |path| {
        Engine::discover_root(cwd, path).map_err(|_| {
            Failure::invalid(
                "Could not resolve the workspace root; check CORRAL_NEXT_ROOT or --root.",
            )
        })
    };
    match actor_from_env() {
        Actor::Owner => resolve(explicit),
        Actor::Assistant => {
            let bound = std::env::var_os("CORRAL_NEXT_ROOT")
                .filter(|path| !path.is_empty())
                .ok_or_else(|| {
                    Failure::new(
                        "refused",
                        "Workspace assistant has no CORRAL_NEXT_ROOT binding.",
                    )
                })?;
            let root = resolve(Some(Path::new(&bound)))?;
            if explicit.is_some() && resolve(explicit)? != root {
                return Err(Failure::new(
                    "refused",
                    "Workspace assistant cannot override its bound workspace.",
                ));
            }
            Ok(root)
        }
        _ => Err(Failure::new(
            "refused",
            "Config proposals are available only to the owner or workspace assistant.",
        )),
    }
}

fn describe(root: &Path, key: Option<String>) -> ProposalResult<Catalog> {
    let mut catalog: Catalog = call(root, CONFIG_CHANGE_CATALOG, ChangeCatalogRequest::default())?;
    if catalog.version != CHANGE_SET_VERSION {
        return Err(Failure::unsupported());
    }
    if let Some(key) = key {
        catalog.fields.retain(|field| field.field == key);
        if catalog.fields.is_empty() {
            return Err(Failure::new(
                "unsupported",
                "That key is not in the daemon's proposal catalog; use config describe to list eligible fields.",
            ));
        }
    }
    Ok(catalog)
}

fn read_submission(path: &Path) -> ProposalResult<Submission> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        // A FIFO must not block the CLI before fstat can reject it.
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .map_err(|_| Failure::invalid("Cannot open the proposal file."))?;
    let metadata = file
        .metadata()
        .map_err(|_| Failure::invalid("Cannot inspect the proposal file."))?;
    if !metadata.is_file() {
        return Err(Failure::invalid("The proposal must be a regular file."));
    }
    let too_large = || Failure::invalid("The proposal file must be at most 64 KiB.");
    if metadata.len() > FILE_MAX as u64 {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    file.take(FILE_MAX as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Failure::invalid("Cannot read the proposal file."))?;
    if bytes.len() > FILE_MAX {
        return Err(too_large());
    }
    let request: Submission = serde_json::from_slice(&bytes).map_err(|_| {
        Failure::invalid(
            "Expected a JSON object with submission and change_set (version and edits).",
        )
    })?;
    if request.change_set.version != CHANGE_SET_VERSION {
        return Err(Failure::new(
            "unsupported",
            "This CLI supports version 1 proposal files.",
        ));
    }
    if !(1..=80).contains(&request.submission.len())
        || !request
            .submission
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    {
        return Err(Failure::invalid(
            "The submission token must use 1–80 ASCII letters, digits, hyphens or underscores.",
        ));
    }
    if !(1..=CHANGE_SET_MAX_EDITS).contains(&request.change_set.edits.len()) {
        return Err(Failure::invalid(
            "A proposal must contain 1 to 16 edit objects.",
        ));
    }
    let edits = serde_json::to_vec(&request.change_set.edits)
        .map_err(|_| Failure::invalid("Cannot encode the proposal edits."))?;
    if edits.len() > CHANGE_SET_MAX_EDIT_BYTES {
        return Err(Failure::invalid(
            "The compact JSON edit array must be at most 24 KiB.",
        ));
    }
    Ok(request)
}

fn check_receipt(status: ProposalStatus) -> ProposalResult<ProposalStatus> {
    if status.state == ProposalState::Saved
        && status.saved_revision.as_deref().is_none_or(str::is_empty)
    {
        return Err(Failure::new(
            "unavailable",
            "The daemon did not return a saved revision; do not treat this proposal as saved.",
        ));
    }
    Ok(status)
}

fn status_lines(
    out: &mut std::io::StdoutLock<'static>,
    status: &ProposalStatus,
) -> std::io::Result<()> {
    let state = match status.state {
        ProposalState::Pending => "pending (awaiting owner review)",
        ProposalState::Saved => "saved",
        ProposalState::Rejected => "rejected",
        ProposalState::Stale => "stale",
        ProposalState::Expired => "expired",
    };
    writeln!(out, "{}: {state}", status.id)?;
    if status.state == ProposalState::Pending {
        writeln!(out, "  expires: {}", status.expires_at)?;
    }
    if let Some(revision) = &status.saved_revision {
        writeln!(out, "  saved revision: {revision}")?;
    }
    Ok(())
}

#[cfg(unix)]
use socket::call;

#[cfg(not(unix))]
fn call<T>(_: &Path, _: &str, _: impl Serialize) -> ProposalResult<T> {
    Err(Failure::new(
        "unsupported",
        "Config proposals require a local Unix workspace daemon.",
    ))
}
