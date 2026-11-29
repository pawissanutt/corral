//! ACP-specific evidence and policy, using the same v2 framing as Pi.
//!
//! Liveness/turn state isn't writer evidence. Even a successful shutdown
//! request acknowledges only the request, not all writers in the checkout.

use std::path::PathBuf;
#[cfg(unix)]
use std::{
    fs::{self, OpenOptions},
    io::{self, Read},
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt},
        net::UnixStream,
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::json;

use super::{SessionRef, SessionStatus, pi::Client};
use crate::{Run, refuse};

#[cfg(unix)]
mod launch;
#[cfg(unix)]
pub use launch::{
    AcpBuildLaunch, AcpLaunchHello, host_executable, start_build, start_build_with_host,
    start_code, start_code_with_host,
};

#[cfg(unix)]
pub(crate) use launch::worker::{
    AcpWorkerLaunch, InitialReceipt, InitialRejected, PendingWorker, observe_initial, send_initial,
    send_reply, start_worker, validate_worker_input, verify_worker_authority,
};
#[cfg(unix)]
pub use launch::worker::{recorded_worker_instance, verified_worker_connection};

pub(crate) const WORKER_INTENT_FILE: &str = "acp-worker-launch.json";

pub(crate) const UNCONFIRMED_WRITER: &str = "ACP checkout writer release is unconfirmed; recover the writer explicitly before reusing this checkout";

pub(crate) fn bound_input_unavailable() -> anyhow::Error {
    refuse("ACP task-bound input is not supported yet", vec![])
}

#[derive(PartialEq, Eq, Deserialize)]
struct Identity {
    harness: String,
    session_id: String,
    role: String,
    profile: String,
    pid: u32,
    instance_id: String,
}

#[derive(Deserialize)]
struct Binding {
    task: String,
    run: String,
    root: Option<PathBuf>,
    actor: Option<String>,
    #[serde(rename = "initialSha256")]
    initial_sha256: Option<String>,
}

#[derive(Deserialize)]
struct Record {
    version: u32,
    #[serde(flatten)]
    identity: Identity,
    generation: String,
    socket: PathBuf,
    cwd: PathBuf,
    binding: Option<Binding>,
}

impl Record {
    fn read(placement: &SessionRef) -> Result<Self> {
        let (_, dir) = placement
            .host_endpoint()
            .context("session has no ACP directory")?;
        #[cfg(unix)]
        return read_private_json(dir, "acp-host.json");
        #[cfg(not(unix))]
        {
            let _ = dir;
            anyhow::bail!("ACP records require Unix file permissions")
        }
    }

    fn validate(&self, placement: &SessionRef, live: &Identity, run: Option<&Run>) -> Result<()> {
        let SessionRef::Acp { inner, socket, .. } = placement else {
            anyhow::bail!("session is not an ACP host");
        };
        ensure!(
            self.version == 1
                && live == &self.identity
                && live.harness == "acp"
                && !live.instance_id.is_empty()
                && self.generation == live.instance_id
                && self.socket == *socket
                && live.pid > 1
                && matches!(inner.as_ref(), SessionRef::Process { pid, .. } if *pid == live.pid),
            "ACP host does not match its recorded process placement and generation"
        );
        if let Some(run) = run {
            ensure!(
                live.session_id == format!("{}_{}", run.task, run.id)
                    && live.role == run.role.as_str()
                    && live.profile == run.profile
                    && self.cwd == run.worktree
                    && self
                        .binding
                        .as_ref()
                        .is_some_and(|b| b.task == run.task && b.run == run.id),
                "ACP host does not match the recorded run"
            );
        }
        Ok(())
    }
}

#[cfg(unix)]
fn verify_private_dir(dir: &std::path::Path) -> Result<u32> {
    let directory = fs::symlink_metadata(dir).context("inspect ACP record directory")?;
    // SAFETY: geteuid only reads the current process identity.
    let uid = unsafe { libc::geteuid() };
    ensure!(
        directory.is_dir() && directory.uid() == uid && directory.mode() & 0o7777 == 0o700,
        "ACP record directory is not private"
    );
    Ok(uid)
}

#[cfg(unix)]
fn read_private_json<T: serde::de::DeserializeOwned>(
    dir: &std::path::Path,
    name: &str,
) -> Result<T> {
    const MAX: u64 = 64 * 1024;
    let uid = verify_private_dir(dir)?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(name))
        .with_context(|| format!("open ACP record {name}"))?;
    let meta = file.metadata().context("inspect ACP record")?;
    ensure!(
        meta.is_file() && meta.uid() == uid && meta.mode() & 0o7777 == 0o600 && meta.len() <= MAX,
        "ACP record is not a bounded private file"
    );
    let mut data = Vec::new();
    file.take(MAX + 1)
        .read_to_end(&mut data)
        .context("read ACP record")?;
    ensure!(data.len() as u64 <= MAX, "ACP record exceeds its bound");
    serde_json::from_slice(&data).map_err(|_| anyhow::anyhow!("invalid ACP record {name}"))
}

// A blocking Unix connect can wait indefinitely if the peer's listen backlog
// is full. Use the caller's same deadline for the dial and framed exchanges.
#[cfg(unix)]
fn connect(socket: &std::path::Path, deadline: Instant) -> Result<UnixStream> {
    use rustix::{
        event::{PollFd, PollFlags, Timespec, poll},
        io::Errno,
        net::{self, AddressFamily, SocketAddrUnix, SocketType},
    };

    ensure!(
        Instant::now() < deadline,
        "ACP socket connection deadline elapsed"
    );
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let fd = net::socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        net::SocketFlags::CLOEXEC | net::SocketFlags::NONBLOCK,
        None,
    )?;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let fd = {
        let fd = net::socket(AddressFamily::UNIX, SocketType::STREAM, None)?;
        rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::CLOEXEC)?;
        fd
    };
    let stream = UnixStream::from(fd);
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    stream.set_nonblocking(true)?;
    let addr = SocketAddrUnix::new(socket)?;
    match net::connect(&stream, &addr) {
        Ok(()) => {}
        Err(Errno::INPROGRESS) => {
            let mut fds = [PollFd::new(&stream, PollFlags::OUT)];
            let remaining = deadline.saturating_duration_since(Instant::now());
            let timeout = Timespec {
                tv_sec: remaining
                    .as_secs()
                    .try_into()
                    .context("ACP connect timeout overflow")?,
                tv_nsec: remaining.subsec_nanos().into(),
            };
            ensure!(
                poll(&mut fds, Some(&timeout))? > 0,
                "ACP socket connection deadline elapsed"
            );
            if let Some(error) = stream.take_error()? {
                return Err(error.into());
            }
        }
        Err(error) => return Err(io::Error::from(error).into()),
    }
    stream.set_nonblocking(false)?;
    Ok(stream)
}

#[derive(Deserialize)]
struct State {
    #[serde(flatten)]
    identity: Identity,
    status: String,
    open: bool,
    #[serde(default)]
    cards: Vec<serde::de::IgnoredAny>,
    last_error: Option<serde::de::IgnoredAny>,
}

pub(super) fn observe(placement: &SessionRef, run: Option<&Run>) -> Result<SessionStatus> {
    let state: State = Client::for_session(placement)?
        .request("get_state", json!({}))
        .context("observe ACP host; checkout writer release is unconfirmed")?;
    Record::read(placement)?.validate(placement, &state.identity, run)?;
    ensure!(
        state.status == "ready",
        "ACP host state is unavailable; checkout writer release is unconfirmed"
    );
    Ok(if !state.cards.is_empty() {
        SessionStatus::Blocked {
            excerpt: "ACP session needs an owner's response".into(),
        }
    } else if state.open {
        SessionStatus::Working
    } else if state.last_error.is_some() {
        SessionStatus::Blocked {
            excerpt: "ACP session reports an error".into(),
        }
    } else {
        SessionStatus::Idle
    })
}

pub(crate) fn observe_run(run: &Run) -> Result<SessionStatus> {
    observe(
        run.session.as_ref().context("run has no ACP session")?,
        Some(run),
    )
}

#[cfg(all(unix, test))]
pub(crate) fn write_test_record(placement: &SessionRef, mut record: serde_json::Value) {
    use std::os::unix::fs::PermissionsExt;

    let (socket, dir) = placement.host_endpoint().unwrap();
    record["version"] = json!(1);
    record["generation"] = record["instance_id"].clone();
    record["socket"] = json!(socket);
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dir.join("acp-host.json"))
        .unwrap();
    serde_json::to_writer(file, &record).unwrap();
}

/// This path never signals the placement or its PID. Verify and shut down over
/// the same connection so reconnecting to an unrelated host cannot stop it.
pub(crate) fn request_shutdown(run: &Run) -> Result<()> {
    #[cfg(unix)]
    {
        #[derive(Deserialize)]
        struct Hello {
            protocol: u32,
            #[serde(flatten)]
            identity: Identity,
        }
        #[derive(Deserialize)]
        struct Shutdown {
            shutting_down: bool,
        }

        let placement = run.session.as_ref().context("run has no ACP session")?;
        let timeout = Duration::from_secs(10);
        let (conn, deadline) = if run.role == crate::Role::Worker {
            verified_worker_connection(run, timeout)?
        } else {
            let (socket, _) = placement.host_endpoint().context("run has no ACP socket")?;
            let deadline = Instant::now() + timeout;
            let conn = connect(socket, deadline).context(UNCONFIRMED_WRITER)?;
            let hello: Hello = Client::request_on(conn.try_clone()?, "hello", json!({}), deadline)?;
            ensure!(hello.protocol == 2, "unsupported ACP bridge protocol");
            Record::read(placement)?.validate(placement, &hello.identity, Some(run))?;
            (conn, deadline)
        };
        let reply: Shutdown = Client::request_on(conn, "shutdown", json!({}), deadline)?;
        ensure!(reply.shutting_down, "ACP host did not acknowledge shutdown");
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = run;
        Err(refuse("ACP stop requires a Unix socket", vec![]))
    }
}
