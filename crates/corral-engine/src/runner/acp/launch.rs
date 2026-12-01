//! Explicit, attended ACP launch. No runner templates or Pi provider options.

use std::{
    env,
    ffi::CString,
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::unix::{
        ffi::OsStrExt,
        fs::{OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{
    Identity, Record, SessionRef, UNCONFIRMED_WRITER, connect, read_private_json,
    verify_private_dir,
};
use crate::{
    Config,
    runner::{
        UncertainWriterLaunch, detach,
        pi::{Client, PiRefusal, build::derived_socket, is_build_id},
    },
};

/// Trusted daemon inputs after owner authentication and explicit ACP capability
/// opt-in. `cwd` must be the selected project checkout, not a client path.
/// The B-id directory must have been freshly reserved by the caller.
#[derive(Clone, Copy)]
pub struct AcpBuildLaunch<'a> {
    pub workspace: &'a Path,
    pub cwd: &'a Path,
    pub data_root: &'a Path,
    pub socket_root: Option<&'a Path>,
    pub id: &'a str,
    pub project: Option<&'a str>,
    pub name: Option<&'a str>,
    pub here: bool,
    pub harness_profile: &'a str,
    pub acp_mode: Option<&'a str>,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
}

#[derive(Debug)]
pub struct AcpLaunchHello {
    pub session_id: String,
    pub profile: String,
    pub role: String,
    pub pid: u32,
    pub instance_id: String,
    pub cwd: PathBuf,
    pub generation: String,
}

/// Resolve the installed host before changing cwd. Do not search the selected
/// checkout via an empty/relative PATH entry.
pub fn host_executable() -> Result<PathBuf> {
    let path = env::var_os("PATH").context("PATH missing; install or update corral-pi")?;
    env::split_paths(&path)
        .filter(|path| path.is_absolute())
        .map(|path| path.join("corral-pi"))
        .find(|path| executable(path))
        .context("installed corral-pi not found on PATH; install or update the Corral host")
}

fn executable(path: &Path) -> bool {
    path.is_file()
        && CString::new(path.as_os_str().as_bytes()).is_ok_and(|path| {
            // SAFETY: path is NUL-terminated and valid for the duration of the call.
            unsafe { libc::access(path.as_ptr(), libc::X_OK) == 0 }
        })
}

pub fn start_build(
    config: &Config,
    launch: AcpBuildLaunch<'_>,
) -> Result<(SessionRef, AcpLaunchHello)> {
    start_build_with_host(config, launch, &host_executable()?)
}

pub fn start_code(
    config: &Config,
    launch: AcpBuildLaunch<'_>,
) -> Result<(SessionRef, AcpLaunchHello)> {
    start_code_with_host(config, launch, &host_executable()?)
}

/// Local executable injection for deterministic integration tests, never an RPC field.
#[doc(hidden)]
pub fn start_build_with_host(
    config: &Config,
    launch: AcpBuildLaunch<'_>,
    host: &Path,
) -> Result<(SessionRef, AcpLaunchHello)> {
    start_interactive(config, launch, "build", host)
}

#[doc(hidden)]
pub fn start_code_with_host(
    config: &Config,
    launch: AcpBuildLaunch<'_>,
    host: &Path,
) -> Result<(SessionRef, AcpLaunchHello)> {
    start_interactive(config, launch, "code", host)
}

pub(super) mod worker;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HostSpec<'a> {
    version: u32,
    session_id: &'a str,
    role: &'a str,
    cwd: &'a Path,
    dir: &'a Path,
    socket: &'a Path,
    profile: &'a str,
    harness: &'a str,
    argv: &'a [String],
    options: Options<'a>,
    interaction: &'a str,
    instance_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    checkout: Option<Checkout<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    binding: Option<WorkerBinding<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    activation_token: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WorkerBinding<'a> {
    task: &'a str,
    run: &'a str,
    root: &'a Path,
    actor: &'static str,
    initial_sha256: &'a str,
}

#[derive(Serialize)]
struct Options<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    effort: Option<&'a str>,
}

#[derive(Serialize)]
struct Checkout<'a> {
    workspace: &'a Path,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
    here: bool,
    corral: &'a Path,
    #[serde(skip)]
    profile_file: &'a Path,
}

fn spec_text(value: &str) -> bool {
    bounded_arg(value) && !value.trim().is_empty()
}

fn bounded_arg(value: &str) -> bool {
    value.len() <= 4096 && !value.contains('\0')
}

fn recordable_option(value: &str) -> bool {
    spec_text(value)
        && !value.chars().any(|ch| {
            ch.is_control()
                || matches!(ch,
        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

fn settings<'a>(
    config: &'a Config,
    profile_name: &'a str,
    overrides: Options<'a>,
) -> Result<(&'a str, &'a [String], Options<'a>)> {
    ensure!(spec_text(profile_name), "invalid ACP harness profile name");
    let profile = config
        .profiles
        .get(profile_name)
        .context("unknown ACP harness profile; configure it in Settings")?;
    let harness = config
        .harnesses
        .get(&profile.harness)
        .context("the ACP profile references an unknown harness")?;
    let argv = harness
        .acp_argv
        .as_deref()
        .context("the selected harness profile is not configured for ACP")?;
    ensure!(
        spec_text(&profile.harness)
            && harness.command.trim().is_empty()
            && harness.model_flag.is_none()
            && harness.effort_flag.is_none()
            && profile.args.is_empty()
            && profile.fallback.is_none(),
        "ACP profiles cannot use a legacy command, model/effort flags, profile args, or Pi fallbacks"
    );
    ensure!(
        (1..=32).contains(&argv.len())
            && spec_text(&argv[0])
            && argv.iter().all(|arg| bounded_arg(arg)),
        "invalid ACP executable argv; require 1–32 entries of at most 4096 bytes, a nonblank program, and no NUL"
    );
    let program = Path::new(&argv[0]);
    ensure!(
        !program.is_absolute() || executable(program),
        "ACP agent executable not found or not executable"
    );
    for (kind, saved, requested) in [
        ("mode", profile.acp_mode.as_deref(), overrides.mode),
        ("model", profile.model.as_deref(), overrides.model),
        ("effort", profile.effort.as_deref(), overrides.effort),
    ] {
        ensure!(
            saved.into_iter().chain(requested).all(recordable_option),
            "invalid ACP {kind} option ID"
        );
    }
    Ok((
        &profile.harness,
        argv,
        Options {
            mode: overrides.mode.or(profile.acp_mode.as_deref()),
            model: overrides.model.or(profile.model.as_deref()),
            effort: overrides.effort.or(profile.effort.as_deref()),
        },
    ))
}

fn start_interactive(
    config: &Config,
    launch: AcpBuildLaunch<'_>,
    role: &str,
    host: &Path,
) -> Result<(SessionRef, AcpLaunchHello)> {
    ensure!(
        host.is_absolute() && executable(host),
        "installed ACP host is not executable"
    );
    ensure!(
        is_build_id(launch.id),
        "invalid: expected build id B-<base36>"
    );
    ensure!(
        role != "code" || (launch.here && launch.project.is_some()),
        "ACP Code requires a selected project checkout"
    );
    ensure!(
        launch.project.is_none_or(spec_text)
            && launch
                .name
                .is_none_or(|name| bounded_arg(name) && !name.chars().any(char::is_control)),
        "invalid ACP checkout project or name"
    );
    let (harness, argv, options) = settings(
        config,
        launch.harness_profile,
        Options {
            mode: launch.acp_mode,
            model: launch.model,
            effort: launch.effort,
        },
    )?;
    let workspace = launch
        .workspace
        .canonicalize()
        .context("resolve ACP workspace")?;
    let cwd = launch
        .cwd
        .canonicalize()
        .context("resolve selected ACP checkout")?;
    let project_path = launch
        .project
        .map(|project| config.effective_project(project))
        .transpose()?
        .map(|project| project.path)
        .unwrap_or_default();
    ensure!(
        cwd.is_dir()
            && workspace
                .join(project_path)
                .canonicalize()
                .context("resolve configured ACP project")?
                == cwd,
        "ACP launch must use the selected workspace project checkout"
    );
    let dir = launch.data_root.join("build").join(launch.id);
    // Reuse only the caller's private, empty B-id reservation. Never recover
    // or replace a prior launch in the same directory.
    verify_private_dir(&dir).context("ACP launch requires a private build reservation")?;
    let dir = dir.canonicalize().context("resolve ACP build directory")?;
    ensure!(
        fs::read_dir(&dir)?.next().is_none(),
        "ACP build reservation is no longer empty"
    );
    let socket = derived_socket(launch.socket_root, &dir)?;
    match fs::symlink_metadata(&socket) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("inspect ACP build socket"),
        Ok(_) => anyhow::bail!("ACP build socket already exists; refusing to replace it"),
    }
    let corral = crate::binary_path()?;
    for path in [&workspace, &cwd, &dir, &socket, &corral] {
        ensure!(
            path.is_absolute() && path.to_str().is_some_and(spec_text),
            "ACP launch paths must be absolute bounded UTF-8 paths"
        );
    }
    let instance_id = random_hex::<16>()?;
    let profile = config.resolve_profile(launch.harness_profile)?;
    // Nonsecret durable intent + exclusive reservation consumption. Do not
    // erase it on error: a child may have prepared a checkout before failing.
    let intent = OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(dir.join("acp-launch.json"))
        .context("consume private ACP build reservation")?;
    serde_json::to_writer(
        &intent,
        &json!({"version": 1, "session_id": launch.id, "role": role,
        "instance_id": instance_id, "profile": launch.harness_profile, "cwd": cwd, "here": launch.here}),
    )?;
    intent.sync_all()?;
    let profile_file = crate::write_profile_file(&dir, &profile)?;
    File::open(&dir)?.sync_all()?;

    let spec = HostSpec {
        version: 1,
        session_id: launch.id,
        role,
        cwd: &cwd,
        dir: &dir,
        socket: &socket,
        profile: launch.harness_profile,
        harness,
        argv,
        options,
        interaction: "attended",
        instance_id: &instance_id,
        checkout: Some(Checkout {
            workspace: &workspace,
            project: launch.project,
            name: launch.name.filter(|name| !name.trim().is_empty()),
            here: launch.here,
            corral: &corral,
            profile_file: &profile_file,
        }),
        binding: None,
        activation_token: None,
    };
    let mut command = Command::new(host);
    command
        .current_dir(&cwd)
        .env("CORRAL_NEXT_ROOT", &workspace);
    for key in [
        "CORRAL_TASK",
        "CORRAL_RUN",
        "CORRAL_ACTOR",
        "CORRAL_FRESH",
        "CORRAL_PI_MANAGED_BUILD",
        "CORRAL_PI_AUTOMATION_POLICY",
    ] {
        command.env_remove(key);
    }
    let (placement, hello, child) = launch_host(command, &spec, |hello, ready| {
        ensure!(
            ready.record.binding.is_none(),
            "ACP interactive host unexpectedly has a task binding"
        );
        validate_checkout(&spec, hello)
    })?;
    reap(child);
    Ok((placement, hello))
}

#[derive(Deserialize)]
struct LiveHello {
    protocol: u32,
    #[serde(flatten)]
    identity: Identity,
    cwd: PathBuf,
    generation: String,
    task: Option<String>,
    run: Option<String>,
    initial_admitted: Option<bool>,
}

#[derive(Deserialize)]
struct ReadyRecord {
    #[serde(flatten)]
    record: Record,
    status: String,
    configured_harness: Option<String>,
    interaction: Option<String>,
    #[serde(default)]
    writer_unexposed: bool,
}

fn random_hex<const N: usize>() -> Result<String> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|_| anyhow!("could not generate ACP launch identity"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Spawn a private host and verify its ready record before returning placement.
/// Role-specific bindings and cwd policy are separate from spawn/hello tracking.
fn launch_host(
    mut command: Command,
    spec: &HostSpec<'_>,
    validate_role: impl FnOnce(&LiveHello, &ReadyRecord) -> Result<()>,
) -> Result<(SessionRef, AcpLaunchHello, Child)> {
    let temp = tempfile::Builder::new()
        .prefix(".acp-spec-")
        .tempfile_in(spec.dir)
        .context("create private ACP specification")?;
    temp.as_file()
        .set_permissions(fs::Permissions::from_mode(0o600))?;
    serde_json::to_writer(temp.as_file(), spec)
        .map_err(|_| anyhow!("could not encode ACP host specification"))?;
    command.args(["acp-host", "--spec"]).arg(temp.path());
    if let Some(checkout) = &spec.checkout {
        command.arg("--profile-file").arg(checkout.profile_file);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    detach(&mut command)?;
    let mut child = command.spawn().context("start installed ACP host")?;
    let stderr = Arc::new(Mutex::new(Vec::new()));
    let capture = child.stderr.take().map(|mut stream| {
        let stderr = Arc::clone(&stderr);
        thread::spawn(move || {
            let mut buf = [0; 1024];
            loop {
                let n = match stream.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                };
                let mut bytes = stderr.lock().unwrap_or_else(|error| error.into_inner());
                let limit = 4096usize.saturating_sub(bytes.len());
                bytes.extend_from_slice(&buf[..n.min(limit)]);
            }
        })
    });
    let placement = SessionRef::Acp {
        socket: spec.socket.into(),
        dir: spec.dir.into(),
        inner: Box::new(SessionRef::Process {
            pid: child.id(),
            dir: spec.dir.into(),
        }),
    };
    let ready = wait_for_hello(&mut child, spec.socket).and_then(|hello| {
        let ready: ReadyRecord = read_private_json(spec.dir, "acp-host.json")?;
        ready.record.validate(&placement, &hello.identity, None)?;
        let expected_status = if spec.role == "worker" {
            "starting"
        } else {
            "ready"
        };
        ensure!(
            hello.protocol == 2
                && hello.identity.session_id == spec.session_id
                && hello.identity.role == spec.role
                && hello.identity.profile == spec.profile
                && hello.identity.instance_id == spec.instance_id
                && hello.generation == spec.instance_id
                && hello.cwd == ready.record.cwd
                && ready.status == expected_status,
            "ACP launch hello does not match the expected ready identity, generation, or cwd"
        );
        validate_role(&hello, &ready)?;
        ensure!(
            child.try_wait()?.is_none(),
            "ACP host exited during launch verification"
        );
        let Identity {
            session_id,
            role,
            profile,
            pid,
            instance_id,
            ..
        } = hello.identity;
        Ok(AcpLaunchHello {
            session_id,
            role,
            profile,
            pid,
            instance_id,
            cwd: hello.cwd,
            generation: hello.generation,
        })
    });
    // No argv/options on disk after handoff/failure. The private launch and
    // checkout records, not this one-time spec, are the recovery evidence.
    drop(temp);
    match ready {
        Ok(hello) => Ok((placement, hello, child)),
        Err(error) => {
            let stopped = stop_owned_host(&mut child);
            if stopped {
                // Don't let a descendant holding stderr delay launch indefinitely.
                for _ in 0..5 {
                    if capture.as_ref().is_none_or(thread::JoinHandle::is_finished) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(10));
                }
            } else {
                reap(child);
            }
            let bytes = stderr.lock().unwrap_or_else(|error| error.into_inner());
            let error = startup_diagnostic(&bytes).map_or(error, |message| anyhow!(message));
            let error = anyhow!(
                "ACP launch failed: {error:#}; its reservation is retained; {UNCONFIRMED_WRITER}"
            );
            if spec.role == "worker" {
                Err(error.context(UncertainWriterLaunch))
            } else {
                Err(error)
            }
        }
    }
}

fn wait_for_hello(child: &mut Child, socket: &Path) -> Result<LiveHello> {
    let deadline = Instant::now() + Duration::from_secs(35);
    loop {
        ensure!(
            child.try_wait()?.is_none(),
            "ACP host exited before verified hello; check the configured executable, authentication and options, or update corral-pi"
        );
        let remaining = deadline.saturating_duration_since(Instant::now());
        ensure!(
            !remaining.is_zero(),
            "ACP host did not become ready before the launch deadline"
        );
        match connect(socket, deadline)
            .and_then(|stream| Client::request_on(stream, "hello", json!({}), deadline))
        {
            Ok(hello) => return Ok(hello),
            Err(error)
                if error
                    .downcast_ref::<PiRefusal>()
                    .is_some_and(|error| error.code == "starting")
                    || error.downcast_ref::<io::Error>().is_some_and(|error| {
                        matches!(
                            error.kind(),
                            io::ErrorKind::NotFound
                                | io::ErrorKind::ConnectionRefused
                                | io::ErrorKind::ConnectionReset
                                | io::ErrorKind::UnexpectedEof
                                | io::ErrorKind::BrokenPipe
                        )
                    }) => {}
            // Do not forward any untrusted host response or malformed payload.
            Err(_) => anyhow::bail!("ACP host did not provide a valid ready hello"),
        }
        thread::sleep(Duration::from_millis(25).min(remaining));
    }
}

fn reap(mut child: Child) {
    thread::spawn(move || {
        let _ = child.wait();
    });
}

fn stop_owned_host(child: &mut Child) -> bool {
    stop_owned_host_status(child).is_ok()
}

fn stop_owned_host_status(child: &mut Child) -> Result<std::process::ExitStatus> {
    if let Some(status) = child.try_wait()? {
        return Ok(status);
    }
    // Never signal a recovered PID or the agent group. This unreaped Child
    // prevents PID reuse; SIGTERM asks the host to perform its own cleanup.
    // SAFETY: child.id() is the PID of the owned, not yet reaped child.
    unsafe {
        libc::kill(child.id() as libc::pid_t, libc::SIGTERM);
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        thread::sleep(Duration::from_millis(25));
    }
    anyhow::bail!("owned ACP host did not exit after shutdown request")
}

fn startup_diagnostic(stderr: &[u8]) -> Option<&'static str> {
    const DIAGNOSTICS: &[&str] = &[
        "ACP checkout has an active or unverified writer",
        "ACP checkout is not the approved Git checkout",
        "ACP checkout ownership could not be verified",
        "ACP checkout writer release could not be verified",
        "could not reserve ACP checkout writer",
        "ACP checkout already exists",
        "could not prepare ACP checkout",
        "ACP task checkout launches are not supported",
        "ACP agent executable not found or not executable",
        "ACP protocol v1 required",
        "ACP requested option not advertised",
        "ACP requested option not verified",
        "ACP agent rejected request; check its configuration or authentication",
        "ACP startup deadline exceeded",
        "ACP subprocess cleanup could not be verified",
    ];
    stderr
        .split(|byte| *byte == b'\n')
        .filter_map(|line| std::str::from_utf8(line).ok())
        .filter_map(|line| line.strip_prefix("corral-pi: "))
        .find_map(|line| DIAGNOSTICS.iter().copied().find(|&message| line == message))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CheckoutRecord {
    version: u32,
    id: String,
    name: String,
    role: String,
    harness: String,
    harness_profile: String,
    pid: u32,
    instance_id: String,
    cwd: PathBuf,
    worktree: PathBuf,
    repo_root: PathBuf,
    workspace_root: PathBuf,
    socket: PathBuf,
    here: bool,
    #[serde(default)]
    trusted_code: bool,
    repository: bool,
    project: Option<String>,
    branch: Option<String>,
    base: Option<String>,
}

fn validate_checkout(spec: &HostSpec<'_>, hello: &LiveHello) -> Result<()> {
    let checkout = spec.checkout.as_ref().context("ACP checkout missing")?;
    let record: CheckoutRecord = read_private_json(spec.dir, "session.json")?;
    ensure!(
        record.version == 1
            && record.id == spec.session_id
            && record.harness == "acp"
            && record.harness_profile == spec.profile
            && record.role == spec.role
            && record.pid == hello.identity.pid
            && record.instance_id == spec.instance_id
            && record.socket == spec.socket
            && record.repo_root == spec.cwd
            && record.workspace_root == checkout.workspace
            && record.project.as_deref() == checkout.project
            && record.repository
            && record.here == checkout.here
            && record.trusted_code == (spec.role == "code")
            && record.cwd == hello.cwd
            && record.worktree == hello.cwd
            && hello.cwd.is_dir()
            && hello.cwd.canonicalize()? == hello.cwd,
        "ACP checkout record does not match the selected project and host identity"
    );
    if checkout.here {
        ensure!(
            hello.cwd == spec.cwd,
            "ACP direct launch changed the selected checkout"
        );
    } else {
        ensure!(
            (1..=40).contains(&record.name.len())
                && record
                    .name
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
                && hello.cwd
                    == spec
                        .cwd
                        .join(".worktrees")
                        .join(format!("build-{}", record.name))
                && record.branch.as_deref() == Some(&format!("build/{}", record.name))
                && record.base.is_some_and(|base| matches!(base.len(), 40 | 64)
                    && base.bytes().all(|byte| byte.is_ascii_hexdigit())),
            "ACP Build did not create a worktree isolated from the selected checkout"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests;
