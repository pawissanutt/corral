//! Staged task worker launch. Only the post-commit delivery path can activate
//! the generation reserved here; starting a host does not start its agent.

use std::{
    env,
    fs::{self, File, OpenOptions},
    io,
    os::unix::{ffi::OsStrExt, fs::OpenOptionsExt, net::UnixStream},
    path::{Path, PathBuf},
    process::{Child, Command},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::super::{
    Record, UNCONFIRMED_WRITER, WORKER_INTENT_FILE, connect, read_private_json, verify_private_dir,
};
use super::{
    HostSpec, LiveHello, Options, ReadyRecord, WorkerBinding, executable, host_executable,
    launch_host, random_hex, reap, settings, spec_text, stop_owned_host_status,
};
use crate::{
    Config, Role, Run, SessionRef,
    config::EffectiveProject,
    refuse,
    runner::{
        InputTag,
        pi::{Client, Disposition, FRAME_MAX, SubmitReply, build::derived_socket},
    },
};

const WORKER_INPUT_MAX: usize = 48 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(10);
const INITIAL_TIMEOUT: Duration = Duration::from_secs(40);
const UNKNOWN: &str = "ACP input delivery unknown; do not resend this input";

pub(crate) struct AcpWorkerLaunch<'a> {
    pub workspace: &'a Path,
    pub run: &'a Run,
    pub dir: &'a Path,
    pub socket_root: Option<&'a Path>,
    pub project: Option<&'a EffectiveProject>,
    pub acp_mode: Option<&'a str>,
    pub attended: bool,
    pub initial: &'a str,
}

/// Keep the actual unreaped child through commit. No PID recovered from disk is
/// ever signalled by rollback. A normal drop hands off to the existing reaper.
pub(crate) struct PendingWorker {
    child: Option<Child>,
    run: Run,
    intent: WorkerIntent,
}

impl PendingWorker {
    pub(crate) fn session(&self) -> &SessionRef {
        self.run
            .session
            .as_ref()
            .expect("staged worker has a session")
    }

    pub(crate) fn rollback(mut self) -> Result<()> {
        let result =
            stop_owned_host_status(self.child.as_mut().expect("staged worker has a child"))
                .and_then(|status| {
                    ensure!(status.success(), "ACP host did not exit cleanly");
                    let (socket, dir) = self
                        .session()
                        .host_endpoint()
                        .expect("staged ACP placement");
                    let terminal: ReadyRecord = read_private_json(dir, "acp-host.json")?;
                    terminal.record.validate(
                        self.session(),
                        &terminal.record.identity,
                        Some(&self.run),
                    )?;
                    self.intent.validate_record(&terminal.record)?;
                    ensure!(
                        terminal.status == "stopped" && terminal.writer_unexposed,
                        "ACP host did not attest that the checkout was never exposed to its agent"
                    );
                    ensure!(
                        fs::symlink_metadata(socket)
                            .is_err_and(|err| err.kind() == io::ErrorKind::NotFound),
                        "ACP socket was not removed by its host"
                    );
                    Ok(())
                });
        result.context(UNCONFIRMED_WRITER)
    }
}

impl Drop for PendingWorker {
    fn drop(&mut self) {
        if let Some(child) = self.child.take() {
            reap(child);
        }
    }
}

// The token is absent from the host journal, hello, diagnostics, and child
// argv/env. The owner-only intent is needed to recover definitely unsent
// committed work after a Corral restart.
#[derive(Serialize, Deserialize)]
struct WorkerIntent {
    version: u32,
    task: String,
    run: String,
    root: PathBuf,
    cwd: PathBuf,
    profile: String,
    harness: String,
    socket: PathBuf,
    instance_id: String,
    initial_sha256: String,
    activation_token: String,
}

impl WorkerIntent {
    fn validate_record(&self, record: &Record) -> Result<()> {
        let binding = record
            .binding
            .as_ref()
            .context("ACP host has no task binding")?;
        ensure!(
            record.identity.session_id == format!("{}_{}", self.task, self.run)
                && record.identity.role == "worker"
                && record.identity.profile == self.profile
                && record.identity.instance_id == self.instance_id
                && record.cwd == self.cwd
                && record.socket == self.socket
                && binding.task == self.task
                && binding.run == self.run
                && binding.root.as_ref() == Some(&self.root)
                && binding.actor.as_deref() == Some("agent")
                && binding.initial_sha256.as_deref() == Some(&self.initial_sha256),
            "ACP host does not match the staged worker launch binding"
        );
        Ok(())
    }

    fn validate_hello(&self, hello: &LiveHello) -> Result<()> {
        ensure!(
            hello.protocol == 2
                && hello.cwd == self.cwd
                && hello.generation == self.instance_id
                && hello.task.as_deref() == Some(&self.task)
                && hello.run.as_deref() == Some(&self.run)
                && hello.initial_admitted.is_some(),
            "ACP worker hello does not match its task, run, cwd and generation"
        );
        Ok(())
    }
}

fn numbered(id: &str, prefix: &str) -> bool {
    id.strip_prefix(prefix)
        .is_some_and(|n| (1..=20).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
}

fn run_dir(workspace: &Path, run: &Run) -> PathBuf {
    workspace
        .join(".corral-next/runs")
        .join(&run.task)
        .join(&run.id)
}

pub(crate) fn validate_worker_input(text: &str) -> Result<()> {
    ensure!(
        !text.trim().is_empty(),
        "ACP worker input must not be blank"
    );
    ensure!(
        text.len() <= WORKER_INPUT_MAX && serde_json::to_vec(text)?.len() <= WORKER_INPUT_MAX,
        "ACP worker input exceeds 48 KiB (including JSON encoding)"
    );
    Ok(())
}

fn digest(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

pub(crate) fn start_worker(config: &Config, launch: AcpWorkerLaunch<'_>) -> Result<PendingWorker> {
    start_worker_with_host(config, launch, &host_executable()?)
}

fn start_worker_with_host(
    config: &Config,
    launch: AcpWorkerLaunch<'_>,
    host: &Path,
) -> Result<PendingWorker> {
    let run = launch.run;
    ensure!(
        run.role == Role::Worker
            && run.session.is_none()
            && run.ended.is_none()
            && numbered(&run.task, "T-")
            && numbered(&run.id, "R"),
        "ACP task launcher requires a new worker with a valid task and run ID"
    );
    ensure!(
        host.is_absolute() && executable(host),
        "installed ACP host is not executable"
    );
    validate_worker_input(launch.initial)?;
    let (harness, argv, options) = settings(
        config,
        &run.profile,
        Options {
            mode: launch.acp_mode,
            model: None,
            effort: None,
        },
    )?;
    ensure!(
        harness == run.harness
            && options.model == run.model.as_deref()
            && options.effort == run.effort.as_deref(),
        "ACP worker profile does not match the planned run"
    );
    let project = launch
        .project
        .context("ACP worker requires a selected project")?;
    let root = launch
        .workspace
        .canonicalize()
        .context("resolve ACP worker workspace")?;
    let cwd = run
        .worktree
        .canonicalize()
        .context("resolve ACP worker checkout")?;
    let repo = root
        .join(&project.path)
        .canonicalize()
        .context("resolve selected ACP worker project")?;
    ensure!(
        cwd.is_dir() && cwd == run.worktree && cwd == repo.join(".worktrees").join(&run.task),
        "ACP worker requires the chosen task checkout"
    );
    verify_private_dir(launch.dir).context("ACP worker requires a private run reservation")?;
    let dir = launch
        .dir
        .canonicalize()
        .context("resolve ACP worker run directory")?;
    ensure!(
        dir == run_dir(&root, run),
        "ACP worker directory does not match the task/run reservation"
    );
    let socket = derived_socket(launch.socket_root, &dir)?;
    match fs::symlink_metadata(&socket) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("inspect ACP worker socket"),
        Ok(_) => anyhow::bail!("ACP worker socket already exists; refusing to replace it"),
    }
    for path in [&root, &cwd, &dir, &socket] {
        ensure!(
            path.is_absolute() && path.to_str().is_some_and(spec_text),
            "ACP worker paths must be absolute bounded UTF-8 paths"
        );
    }
    let exports = [
        (
            "CORRAL_NEXT_ROOT",
            root.to_str().context("ACP worker root is not UTF-8")?,
        ),
        ("CORRAL_TASK", run.task.as_str()),
        ("CORRAL_RUN", run.id.as_str()),
        ("CORRAL_ACTOR", "agent"),
    ];
    for (key, value) in &project.env {
        if key.starts_with("CORRAL_") {
            ensure!(
                exports.iter().any(|(k, v)| *k == key && *v == value),
                "project environment conflicts with ACP worker binding: {key}"
            );
        }
    }
    let mut command = Command::new(host);
    // Keep ordinary runtime environment (PATH, HOME, harness auth), not ambient
    // Corral authority or the legacy project's command environment/wrapper.
    for (key, _) in env::vars_os() {
        if key.as_bytes().starts_with(b"CORRAL_") {
            command.env_remove(key);
        }
    }
    command.current_dir(&cwd).envs(exports);

    let intent = WorkerIntent {
        version: 1,
        task: run.task.clone(),
        run: run.id.clone(),
        root: root.clone(),
        cwd: cwd.clone(),
        profile: run.profile.clone(),
        harness: run.harness.clone(),
        socket: socket.clone(),
        instance_id: random_hex::<16>()?,
        initial_sha256: digest(launch.initial),
        activation_token: random_hex::<32>()?,
    };
    let session_id = format!("{}_{}", run.task, run.id);
    let spec = HostSpec {
        version: 1,
        session_id: &session_id,
        role: "worker",
        cwd: &cwd,
        dir: &dir,
        socket: &socket,
        profile: &run.profile,
        harness,
        argv,
        options,
        interaction: if launch.attended {
            "attended"
        } else {
            "unattended"
        },
        instance_id: &intent.instance_id,
        checkout: None,
        activation_token: Some(&intent.activation_token),
        binding: Some(WorkerBinding {
            task: &run.task,
            run: &run.id,
            root: &root,
            actor: "agent",
            initial_sha256: &intent.initial_sha256,
        }),
    };
    // Consume the worker reservation exclusively; don't replace recovery evidence.
    ensure!(
        !dir.join("acp-host.json").try_exists()? && !dir.join("session.json").try_exists()?,
        "ACP worker run reservation already has a host record"
    );
    let file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(dir.join(WORKER_INTENT_FILE))
        .context("consume ACP worker launch reservation")?;
    serde_json::to_writer(&file, &intent)?;
    file.sync_all()?;
    File::open(&dir)?.sync_all()?;
    let (session, _, child) = launch_host(command, &spec, |hello, ready| {
        intent.validate_record(&ready.record)?;
        intent.validate_hello(hello)?;
        ensure!(
            ready.configured_harness.as_deref() == Some(harness)
                && ready.interaction.as_deref() == Some(spec.interaction),
            "ACP worker host does not match the configured harness and interaction policy"
        );
        ensure!(
            hello.initial_admitted == Some(false),
            "ACP worker was not idle at launch"
        );
        Ok(())
    })?;
    let mut run = run.clone();
    run.session = Some(session);
    Ok(PendingWorker {
        child: Some(child),
        run,
        intent,
    })
}

fn read_intent(run: &Run) -> Result<(&SessionRef, WorkerIntent)> {
    ensure!(
        run.role == Role::Worker,
        "ACP worker operation requires the worker role"
    );
    let placement = run
        .session
        .as_ref()
        .context("run has no ACP worker session")?;
    let SessionRef::Acp { socket, dir, inner } = placement else {
        anyhow::bail!("run is not placed in an ACP worker session");
    };
    let intent: WorkerIntent = read_private_json(dir, WORKER_INTENT_FILE)?;
    ensure!(
        intent.version == 1
            && intent.task == run.task
            && intent.run == run.id
            && intent.profile == run.profile
            && intent.harness == run.harness
            && intent.cwd == run.worktree
            && intent.socket == *socket
            && intent.root.is_absolute()
            && run_dir(&intent.root, run) == *dir
            && matches!(inner.as_ref(), SessionRef::Process { dir: process_dir, .. } if process_dir == dir),
        "ACP launch intent does not match the committed worker placement"
    );
    Ok((placement, intent))
}

/// Pinned generation from the private launch intent, not the mutable host journal.
pub fn recorded_worker_instance(run: &Run) -> Result<String> {
    Ok(read_intent(run)?.1.instance_id)
}

fn connect_worker(
    run: &Run,
    timeout: Duration,
) -> Result<(UnixStream, Instant, LiveHello, WorkerIntent)> {
    let (placement, intent) = read_intent(run)?;
    let (socket, dir) = placement.host_endpoint().expect("verified ACP placement");
    let deadline = Instant::now() + timeout;
    let connection = connect(socket, deadline).context("connect to ACP worker host")?;
    let hello: LiveHello =
        Client::request_on(connection.try_clone()?, "hello", json!({}), deadline)
            .map_err(|_| anyhow!("could not verify live ACP worker hello"))?;
    let ready: ReadyRecord = read_private_json(dir, "acp-host.json")?;
    ready
        .record
        .validate(placement, &hello.identity, Some(run))?;
    intent.validate_record(&ready.record)?;
    intent.validate_hello(&hello)?;
    ensure!(
        matches!(ready.status.as_str(), "starting" | "ready"),
        "ACP worker host is not available"
    );
    Ok((connection, deadline, hello, intent))
}

/// For owner controls that must verify a task-bound host before changing it.
/// Send on the returned connection (never reconnect after verification).
pub fn verified_worker_connection(run: &Run, timeout: Duration) -> Result<(UnixStream, Instant)> {
    let (connection, deadline, _, _) = connect_worker(run, timeout)?;
    Ok((connection, deadline))
}

pub(crate) fn verify_worker_authority(run: &Run) -> Result<()> {
    let (_, _, hello, _) = connect_worker(run, IO_TIMEOUT)?;
    ensure!(
        run.ended.is_none() && hello.initial_admitted == Some(true),
        "ACP worker has not admitted the bound initial input"
    );
    Ok(())
}

/// Only dispatch's exclusive durable post-commit claim calls this. No retries
/// here: once the mutation is sent, missing/malformed replies mean unknown.
pub(crate) fn send_initial(run: &Run, text: &str) -> Result<SubmitReply> {
    validate_worker_input(text)?;
    ensure!(run.ended.is_none(), "ACP initial input requires a live run");
    let (conn, deadline, hello, intent) = connect_worker(run, INITIAL_TIMEOUT)?;
    ensure!(
        digest(text) == intent.initial_sha256,
        "ACP initial input does not match the staged prompt"
    );
    ensure!(
        hello.initial_admitted == Some(false),
        "ACP worker initial input was already admitted"
    );
    let id = format!("initial:{}", run.id);
    let args = json!({
        "input_id": id, "text": text, "instance_id": intent.instance_id,
        "activation_token": intent.activation_token,
    });
    submit_receipt(conn, deadline, "acp_worker_initial", args, &id, false)
}

/// The matching host explicitly rejected this input. Distinct from a missing
/// reply, write failure, or unconfirmed frame, none of which permit resending.
#[derive(Debug)]
pub(crate) struct InitialRejected;

impl std::fmt::Display for InitialRejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ACP worker rejected the initial input")
    }
}

impl std::error::Error for InitialRejected {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InitialReceipt {
    Delivered,
    Rejected,
    Unknown,
}

pub(crate) fn observe_initial(run: &Run) -> Result<Option<InitialReceipt>> {
    let (conn, deadline, _, intent) = connect_worker(run, IO_TIMEOUT)?;
    let id = format!("initial:{}", run.id);
    let reply: SubmitReply = Client::request_on(conn, "acp_worker_initial_status", json!({
        "input_id": id, "instance_id": intent.instance_id, "activation_token": intent.activation_token,
    }), deadline).map_err(|_| anyhow!("could not observe ACP worker initial receipt"))?;
    check_receipt_id(&reply, &id)?;
    ensure!(reply.request_id == id, "{UNKNOWN}");
    use InitialReceipt::*;
    Ok(match reply.disposition {
        Disposition::Started if reply.turn.is_some_and(|turn| turn > 0) => Some(Delivered),
        Disposition::Rejected if reply.reason.as_deref() == Some("initial_not_received") => None,
        Disposition::Rejected => Some(Rejected),
        _ => Some(Unknown),
    })
}

pub(crate) fn send_reply(run: &Run, text: &str, tag: Option<InputTag<'_>>) -> Result<SubmitReply> {
    validate_worker_input(text).map_err(|error| refuse(error.to_string(), vec![]))?;
    if run.ended.is_some() {
        return Err(refuse("ACP reply requires a live worker run", vec![]));
    }
    if tag.is_some_and(|tag| tag.to.is_some() || !tag.attachments.is_empty()) {
        return Err(refuse(
            "ACP worker replies are text-only and cannot target a delegated session",
            vec![],
        ));
    }
    let generated;
    let id = if let Some(tag) = tag {
        tag.input_id
    } else {
        generated = format!("reply:{}", random_hex::<16>()?);
        &generated
    };
    if !(1..=80).contains(&id.len())
        || id.starts_with("initial:")
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
    {
        return Err(refuse("invalid ACP reply input ID", vec![]));
    }
    let mut args = json!({"input_id": id, "text": text, "origin": "owner",
        "busy_policy": if tag.is_some_and(|t| t.follow_up) { "follow_up" } else { "steer" }});
    if let Some(tag) = tag {
        for (key, value) in [("typed_at", tag.typed_at), ("device", tag.device)] {
            if let Some(value) = value {
                args[key] = json!(value);
            }
        }
    }
    if serde_json::to_vec(&args)?.len() >= FRAME_MAX - 256 {
        return Err(refuse(
            "ACP worker reply metadata exceeds the transport bound",
            vec![],
        ));
    }
    let (conn, deadline, hello, _) = connect_worker(run, IO_TIMEOUT).map_err(|_| {
        refuse(
            "could not verify the live ACP worker before sending",
            vec![],
        )
    })?;
    if hello.initial_admitted != Some(true) {
        return Err(refuse(
            "ACP worker has not admitted its initial input",
            vec![],
        ));
    }
    submit_receipt(conn, deadline, "submit_input", args, id, true)
}

fn check_receipt_id(reply: &SubmitReply, id: &str) -> Result<()> {
    ensure!(
        !reply.request_id.is_empty() && reply.input.as_deref() == Some(id),
        "{UNKNOWN}"
    );
    Ok(())
}

fn submit_receipt(
    conn: UnixStream,
    deadline: Instant,
    command: &str,
    args: Value,
    id: &str,
    allow_queue: bool,
) -> Result<SubmitReply> {
    // Never surface arbitrary host payloads (which may echo credentials or input).
    let mut reply: SubmitReply =
        Client::request_on(conn, command, args, deadline).map_err(|_| anyhow!("{UNKNOWN}"))?;
    check_receipt_id(&reply, id)?;
    if command == "acp_worker_initial" {
        ensure!(reply.request_id == id, "{UNKNOWN}");
    }
    match reply.disposition {
        Disposition::Started if reply.turn.is_some_and(|turn| turn > 0) => {}
        Disposition::Queued if allow_queue => {}
        Disposition::Rejected if !allow_queue => return Err(InitialRejected.into()),
        Disposition::Rejected
            if reply.reason.as_deref()
                != Some("delivery unknown; this input will not be replayed") =>
        {
            return Err(refuse("ACP worker rejected input", vec![]));
        }
        _ => anyhow::bail!("{UNKNOWN}"),
    }
    reply.reason = None;
    Ok(reply)
}

#[cfg(test)]
mod tests;
