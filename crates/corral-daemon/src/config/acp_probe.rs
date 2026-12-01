//! Explicit scratch probes. Never used by config saves or session launch.
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::unix::{
        fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
        process::CommandExt,
    },
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Result, ensure};
use corral_engine::{Config, config::HarnessKind, refuse};
use corral_protocol::acp::{
    AcpProbe, AcpProbeFailure, AcpProbeOutcome, AcpStartupOptions, HarnessAcpProbe,
};
use rustix::{
    fs::{OFlags, fcntl_getfl, fcntl_setfl},
    process::{Pid, Signal, kill_process_group},
};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{
    conn::{Conn, reply},
    state::Shared,
};

const DEADLINE: Duration = Duration::from_secs(40);
const REAP_GRACE: Duration = Duration::from_secs(6);
const OUTPUT_MAX: usize = 64 * 1024;
const SETTINGS_MAX: usize = 24 * 1024;
const CACHE_MAX: usize = 32;

#[derive(Default)]
pub(crate) struct Probes {
    busy: Arc<AtomicBool>,
    last: Mutex<Vec<([u8; 32], AcpProbe)>>,
}

impl Probes {
    pub(crate) fn matching(&self, config: &Config) -> Vec<AcpProbe> {
        let last = self.last.lock().unwrap_or_else(|error| error.into_inner());
        let mut bytes = 0;
        last.iter()
            .rev()
            .filter_map(|(key, probe)| {
                let effective = Effective::get(config, &probe.profile)?;
                if effective.key()? != *key {
                    return None;
                }
                let len = crate::views::json_len(probe).ok()?;
                if bytes + len > SETTINGS_MAX {
                    return None;
                }
                bytes += len;
                Some(probe.clone())
            })
            .collect()
    }

    fn record(&self, key: [u8; 32], probe: AcpProbe) {
        let mut last = self.last.lock().unwrap_or_else(|error| error.into_inner());
        last.retain(|(_, old)| old.profile != probe.profile);
        if last.len() == CACHE_MAX {
            last.remove(0);
        }
        last.push((key, probe));
    }
}

struct Effective<'a> {
    name: &'a str,
    profile: &'a corral_engine::config::Profile,
    harness: &'a corral_engine::config::Harness,
    argv: &'a [String],
    options: AcpStartupOptions,
}

impl<'a> Effective<'a> {
    fn get(config: &'a Config, name: &'a str) -> Option<Self> {
        let resolved = config.resolved(name)?;
        if resolved.kind != HarnessKind::Acp {
            return None;
        }
        let profile = resolved.profile;
        let harness = resolved.harness;
        let argv = harness.acp_argv.as_deref()?;
        Some(Self {
            name,
            profile,
            harness,
            argv,
            options: AcpStartupOptions {
                mode: profile.acp_mode.clone(),
                model: profile.model.clone(),
                effort: profile.effort.clone(),
            },
        })
    }

    fn key(&self) -> Option<[u8; 32]> {
        // Include the complete profile and harness. A conflicting legacy field on
        // either one invalidates a prior observation too, not just argv/option edits.
        Some(
            Sha256::digest(serde_json::to_vec(&(self.name, self.profile, self.harness)).ok()?)
                .into(),
        )
    }
}

#[derive(Serialize)]
struct Spec<'a> {
    version: u8,
    profile: &'a str,
    harness: &'a str,
    argv: &'a [String],
    options: &'a AcpStartupOptions,
    cwd: &'a Path,
}

#[derive(Default)]
pub(crate) struct Pending(Option<Running>);

struct Running {
    id: Value,
    profile: String,
    key: [u8; 32],
    attempt: Attempt,
    _lease: Lease,
}

impl Pending {
    pub(crate) fn start(
        &mut self,
        conn: &mut dyn Conn,
        shared: &Shared,
        id: Value,
        request: HarnessAcpProbe,
    ) -> Result<()> {
        let scratch = std::env::temp_dir()
            .canonicalize()
            .ok()
            .filter(|path| !path.starts_with(shared.root()))
            .unwrap_or_else(|| Path::new("/tmp").to_path_buf());
        self.start_at(conn, shared, id, request, &scratch, Path::new("corral-pi"))
    }

    fn start_at(
        &mut self,
        conn: &mut dyn Conn,
        shared: &Shared,
        id: Value,
        request: HarnessAcpProbe,
        scratch: &Path,
        host: &Path,
    ) -> Result<()> {
        let HarnessAcpProbe { profile } = request;
        ensure!(valid_profile(&profile), "invalid: invalid ACP profile name");
        let lease = Lease::try_start(&shared.acp_probes)?;
        let config = load(shared.root())
            .ok_or_else(|| refuse("ACP probe requires valid saved configuration", vec![]))?;
        let effective = Effective::get(&config, &profile)
            .ok_or_else(|| refuse("Choose a configured ACP profile", vec![]))?;
        let key = effective
            .key()
            .ok_or_else(|| refuse("Could not resolve an effective ACP profile", vec![]))?;
        match Attempt::start(scratch, host, &effective, DEADLINE) {
            Ok(attempt) => {
                self.0 = Some(Running {
                    id,
                    profile,
                    key,
                    attempt,
                    _lease: lease,
                });
                Ok(())
            }
            Err(reason) => finish(
                conn,
                shared,
                id,
                profile,
                key,
                AcpProbeOutcome::Error { reason },
            ),
        }
    }

    pub(crate) fn flush(&mut self, shared: &Shared, conn: &mut dyn Conn) -> Result<()> {
        if shared.lock().stop {
            self.0.take();
            return Ok(());
        }
        let outcome = self.0.as_mut().and_then(|running| running.attempt.poll());
        if let Some(mut outcome) = outcome
            && let Some(Running {
                id,
                profile,
                key,
                mut attempt,
                _lease,
            }) = self.0.take()
        {
            if !attempt.reap() {
                outcome = AcpProbeOutcome::Error {
                    reason: AcpProbeFailure::CleanupUnconfirmed,
                };
            }
            drop(attempt);
            finish(conn, shared, id, profile, key, outcome)?;
        }
        Ok(())
    }
}

fn valid_profile(name: &str) -> bool {
    !name.is_empty() && name.len() <= 256 && !name.chars().any(char::is_control)
}

/// Check the whole saved file set: profiles may name configs defined only in fragments.
fn load(root: &Path) -> Option<Config> {
    let files = corral_engine::config::set::read(&root.join(crate::STATE_DIR)).ok()?;
    Config::check_files(root, &files).ok()
}

fn finish(
    conn: &mut dyn Conn,
    shared: &Shared,
    id: Value,
    profile: String,
    key: [u8; 32],
    outcome: AcpProbeOutcome,
) -> Result<()> {
    if load(shared.root())
        .as_ref()
        .and_then(|config| Effective::get(config, &profile))
        .and_then(|effective| effective.key())
        != Some(key)
    {
        return crate::conn::error(
            conn,
            id,
            corral_protocol::rpc::ErrorCode::Conflict,
            "ACP profile changed during the probe; run it again for the saved profile",
        );
    }
    let probe = AcpProbe {
        profile,
        probed_at: jiff::Timestamp::now().to_string(),
        outcome,
    };
    shared.acp_probes.record(key, probe.clone());
    shared.publish();
    reply(conn, id, probe)
}

struct Lease(Arc<AtomicBool>);
impl Lease {
    fn try_start(probes: &Probes) -> Result<Self> {
        if probes.busy.swap(true, Ordering::AcqRel) {
            return Err(crate::ops::WorkerBusy.into());
        }
        Ok(Self(probes.busy.clone()))
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

struct Attempt {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: Option<ChildStdout>,
    bytes: Vec<u8>,
    expected: AcpStartupOptions,
    deadline: Instant,
    reaped: bool,
    _scratch: tempfile::TempDir,
}

impl Attempt {
    fn start(
        state: &Path,
        host: &Path,
        effective: &Effective<'_>,
        limit: Duration,
    ) -> Result<Self, AcpProbeFailure> {
        // Scratch is unique, private, and discarded after reaping. No checkout or Corral
        // task/run path is put in the probe spec. argv is the immutable config snapshot.
        let invalid = |_| AcpProbeFailure::InvalidSpec;
        let scratch = tempfile::Builder::new()
            .prefix("acp-probe-")
            .permissions(PermissionsExt::from_mode(0o700))
            .tempdir_in(state)
            .map_err(invalid)?;
        let dir = scratch.path().canonicalize().map_err(invalid)?;
        let cwd = dir.join("cwd");
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&cwd)
            .map_err(invalid)?;
        let path = dir.join("spec.json");
        let spec = Spec {
            version: 1,
            profile: effective.name,
            harness: &effective.profile.harness,
            argv: effective.argv,
            options: &effective.options,
            cwd: &cwd,
        };
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(invalid)?;
        serde_json::to_writer(&mut file, &spec).map_err(|_| AcpProbeFailure::InvalidSpec)?;
        file.flush().map_err(invalid)?;
        drop(file);
        let mut command = Command::new(host);
        command
            .arg("acp-probe")
            .arg("--spec")
            .arg(path)
            .env("PWD", &cwd)
            .current_dir(cwd)
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // Do not inherit Corral run or workspace bindings. Provider configuration is
        // left to the ACP executable; neither daemon nor probe initiates authentication.
        for key in [
            "CORRAL_TASK",
            "CORRAL_RUN",
            "CORRAL_ACTOR",
            "CORRAL_FRESH",
            "CORRAL_NEXT_ROOT",
            "CORRAL_ROOT",
        ] {
            command.env_remove(key);
        }
        if let Some(path) = std::env::var_os("PATH") {
            let absolute =
                std::env::join_paths(std::env::split_paths(&path).filter(|dir| dir.is_absolute()))
                    .map_err(|_| AcpProbeFailure::HostUnavailable)?;
            command.env("PATH", absolute);
        }
        let child = command
            .spawn()
            .map_err(|_| AcpProbeFailure::HostUnavailable)?;
        let mut attempt = Self {
            child,
            stdin: None,
            stdout: None,
            bytes: Vec::new(),
            expected: effective.options.clone(),
            deadline: Instant::now() + limit,
            reaped: false,
            _scratch: scratch,
        };
        attempt.stdin = attempt.child.stdin.take();
        attempt.stdout = attempt.child.stdout.take();
        let stdout = attempt
            .stdout
            .as_ref()
            .ok_or(AcpProbeFailure::HostOutputInvalid)?;
        let flags = fcntl_getfl(stdout).map_err(|_| AcpProbeFailure::HostOutputInvalid)?;
        fcntl_setfl(stdout, flags | OFlags::NONBLOCK)
            .map_err(|_| AcpProbeFailure::HostOutputInvalid)?;
        Ok(attempt)
    }

    fn poll(&mut self) -> Option<AcpProbeOutcome> {
        use AcpProbeFailure::*;
        let error = |reason| Some(AcpProbeOutcome::Error { reason });
        if Instant::now() >= self.deadline {
            return error(HostTimeout);
        }
        if !self.drain() {
            return error(HostOutputInvalid);
        }
        match self.child.try_wait() {
            Ok(None) => None,
            Ok(Some(status)) => {
                self.reaped = true;
                if !status.success() || !self.drain() || self.stdout.is_some() {
                    return error(HostOutputInvalid);
                }
                let outcome = serde_json::from_slice::<AcpProbeOutcome>(&self.bytes).ok();
                match outcome {
                    Some(AcpProbeOutcome::Ok { settings })
                        if settings.requested == self.expected
                            && crate::sessions::acp::valid_settings(&settings) =>
                    {
                        Some(AcpProbeOutcome::Ok { settings })
                    }
                    Some(outcome @ AcpProbeOutcome::Error { reason }) if reason != Other => {
                        Some(outcome)
                    }
                    _ => error(HostOutputInvalid),
                }
            }
            Err(_) => error(HostOutputInvalid),
        }
    }

    fn drain(&mut self) -> bool {
        let mut buf = [0; 8192];
        while let Some(stdout) = &mut self.stdout {
            match stdout.read(&mut buf) {
                Ok(0) => self.stdout = None,
                Ok(n) if self.bytes.len() + n <= OUTPUT_MAX => {
                    self.bytes.extend_from_slice(&buf[..n])
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                _ => return false,
            }
        }
        true
    }

    fn reap(&mut self) -> bool {
        if self.reaped {
            return true;
        }
        // Closing the guard asks the adapter to reap its detached ACP transport. Never
        // use a numeric group address after reaping this direct child.
        self.stdin.take();
        let deadline = Instant::now() + REAP_GRACE;
        while Instant::now() < deadline {
            if !self.drain() {
                self.stdout.take();
            }
            if let Ok(Some(status)) = self.child.try_wait() {
                self.reaped = true;
                return status.success()
                    && self.drain()
                    && self.stdout.is_none()
                    && matches!(
                        serde_json::from_slice::<AcpProbeOutcome>(&self.bytes),
                        Ok(AcpProbeOutcome::Ok { .. }
                            | AcpProbeOutcome::Error {
                                reason: AcpProbeFailure::TransportLost
                                    | AcpProbeFailure::StartupTimeout
                            })
                    );
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if let Some(pid) = Pid::from_raw(self.child.id() as i32) {
            let _ = kill_process_group(pid, Signal::KILL);
        }
        let _ = self.child.wait();
        self.reaped = true;
        false
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        self.reap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::os::unix::fs::MetadataExt;

    const CONFIG: &str = "[harnesses.external]\nacp_argv = ['fake $host', 'arg; with spaces']\n[profiles.fixture]\nharness = 'external'\nmode = 'review me'\n";

    fn fake(path: &Path, body: &str) {
        fs::write(path, format!("#!/bin/sh\nset -eu\n{body}\n")).unwrap();
        fs::set_permissions(path, PermissionsExt::from_mode(0o700)).unwrap();
    }

    fn outcome(attempt: &mut Attempt) -> AcpProbeOutcome {
        loop {
            if let Some(result) = attempt.poll() {
                return result;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn acp_probe_loads_config_whose_main_file_needs_a_fragment() {
        let fixture = crate::tests::Fixture::new();
        let state = fixture.root().join(crate::STATE_DIR);
        fs::write(
            state.join("corral.toml"),
            format!("{CONFIG}[defaults]\nprofile = 'split'\n"),
        )
        .unwrap();
        fs::create_dir(state.join("config")).unwrap();
        fs::write(
            state.join("config/x.toml"),
            "[profiles.split]\nharness = 'pi'\n",
        )
        .unwrap();
        let config = load(fixture.root()).expect("saved file set is valid");
        assert!(Effective::get(&config, "fixture").is_some());
    }

    #[test]
    fn acp_probe_uses_private_scratch_and_literal_config_and_discards_host_stderr() {
        let dir = tempfile::tempdir().unwrap();
        let host = dir.path().join("fake-host");
        fake(
            &host,
            r#"
            test "$1" = acp-probe && test "$2" = --spec && test "$#" = 3
            test -f "$3" && test "$(pwd -P)" = "${3%/*}/cwd"
            test -z "$(ls -A)"
            test -z "${CORRAL_NEXT_ROOT-}${CORRAL_TASK-}${CORRAL_RUN-}${CORRAL_ACTOR-}"
            printf 'never returned as stderr\n' >&2
            # The daemon leaves stdin open, then asks for owned cleanup on EOF.
            read -r ignored || :
            printf '%s\n' '{"status":"error","reason":"transport_lost"}'
        "#,
        );
        let config = Config::parse(CONFIG).unwrap();
        let effective = Effective::get(&config, "fixture").unwrap();
        let mut attempt =
            Attempt::start(dir.path(), &host, &effective, Duration::from_secs(2)).unwrap();
        let scratch = attempt._scratch.path().to_owned();
        let path = scratch.join("spec.json");
        for (path, mode) in [
            (&scratch, 0o700),
            (&scratch.join("cwd"), 0o700),
            (&path, 0o600),
        ] {
            assert_eq!(path.metadata().unwrap().mode() & 0o777, mode);
        }
        let spec: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(
            spec,
            json!({"version":1, "profile":"fixture", "harness":"external",
            "argv":["fake $host","arg; with spaces"], "options":{"mode":"review me"},
            "cwd":scratch.canonicalize().unwrap().join("cwd")})
        );
        attempt.stdin.take();
        assert_eq!(
            outcome(&mut attempt),
            AcpProbeOutcome::Error {
                reason: AcpProbeFailure::TransportLost
            }
        );
        drop(attempt);
        assert!(!scratch.exists());
    }

    #[test]
    fn acp_probe_output_is_bounded_and_failures_are_value_free() {
        let dir = tempfile::tempdir().unwrap();
        let host = dir.path().join("fake-host");
        let config = Config::parse(CONFIG).unwrap();
        let effective = Effective::get(&config, "fixture").unwrap();
        for body in [
            "head -c 70000 /dev/zero",
            "echo raw-secret",
            "echo '{\"status\":\"error\",\"reason\":\"raw-secret\"}'",
        ] {
            fake(&host, body);
            let mut attempt =
                Attempt::start(dir.path(), &host, &effective, Duration::from_secs(2)).unwrap();
            assert_eq!(
                outcome(&mut attempt),
                AcpProbeOutcome::Error {
                    reason: AcpProbeFailure::HostOutputInvalid
                }
            );
        }
    }

    #[test]
    fn acp_probe_reply_and_settings_only_report_the_same_effective_profile() {
        use crate::views::Rows;
        use corral_protocol::{frame::Frame, rpc, subscription::Topic};

        #[derive(Default)]
        struct Capture(Vec<rpc::Response>);
        impl Conn for Capture {
            fn send_frame(&mut self, frame: &Frame) -> Result<()> {
                self.0.push(serde_json::from_slice(&frame.payload)?);
                Ok(())
            }
        }
        let fixture = crate::tests::Fixture::new();
        let shared = fixture.shared();
        let path = shared.root().join(".corral-next/corral.toml");
        fs::write(&path, CONFIG).unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let host = scratch.path().join("fake-host");
        fake(
            &host,
            r#"printf '%s\n' '{"status":"ok","settings":{"requested":{"mode":"review me"},"options":[]}}'"#,
        );
        let mut conn = Capture::default();
        let mut pending = Pending::default();
        let request = || HarnessAcpProbe {
            profile: "fixture".into(),
        };
        let flush = |pending: &mut Pending, conn: &mut Capture| {
            let deadline = Instant::now() + Duration::from_secs(2);
            while pending.0.is_some() && Instant::now() < deadline {
                pending.flush(shared, conn).unwrap();
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(pending.0.is_none());
        };
        pending
            .start_at(
                &mut conn,
                shared,
                json!(1),
                request(),
                scratch.path(),
                &host,
            )
            .unwrap();
        // Before inspecting the child result, replace the saved effective profile.
        fs::write(&path, CONFIG.replace("review me", "new mode")).unwrap();
        flush(&mut pending, &mut conn);
        let rpc::ResponseOutcome::Error { error } = &conn.0[0].outcome else {
            panic!("expected conflict")
        };
        assert_eq!(error.code, rpc::ErrorCode::Conflict);
        let rows = shared.row_cache.get(shared, Topic::Settings).unwrap();
        let Rows::Settings(rows) = &*rows else {
            panic!("expected Settings rows")
        };
        assert!(rows[0].acp_probes.is_empty());

        fs::write(&path, CONFIG).unwrap();
        pending
            .start_at(
                &mut conn,
                shared,
                json!(2),
                request(),
                scratch.path(),
                &host,
            )
            .unwrap();
        flush(&mut pending, &mut conn);
        let rpc::ResponseOutcome::Result { result } = &conn.0[1].outcome else {
            panic!("expected result")
        };
        let probe: AcpProbe = serde_json::from_value(result.clone()).unwrap();
        assert!(matches!(probe.outcome, AcpProbeOutcome::Ok { .. }));
        assert!(probe.probed_at.parse::<jiff::Timestamp>().is_ok());
        let rows = shared.row_cache.get(shared, Topic::Settings).unwrap();
        let Rows::Settings(rows) = &*rows else {
            panic!("expected Settings rows")
        };
        assert_eq!(rows[0].acp_probes, vec![probe]);
    }

    #[test]
    fn acp_probe_is_serial_and_only_matching_effective_config_is_reported() {
        let probes = Probes::default();
        let lease = Lease::try_start(&probes).unwrap();
        assert!(Lease::try_start(&probes).is_err());
        drop(lease);
        assert!(Lease::try_start(&probes).is_ok());
        let config = Config::parse(CONFIG).unwrap();
        let key = Effective::get(&config, "fixture").unwrap().key().unwrap();
        assert!(probes.matching(&config).is_empty());
        probes.record(
            key,
            AcpProbe {
                profile: "fixture".into(),
                probed_at: "2026-01-01T00:00:00Z".into(),
                outcome: AcpProbeOutcome::Error {
                    reason: AcpProbeFailure::AgentRejected,
                },
            },
        );
        let unrelated = Config::parse(&format!("{CONFIG}\n# unrelated edit")).unwrap();
        assert_eq!(
            probes.matching(&unrelated)[0].probed_at,
            "2026-01-01T00:00:00Z"
        );
        let changed = Config::parse(&CONFIG.replace("arg; with spaces", "new arg")).unwrap();
        assert!(probes.matching(&changed).is_empty());
        let changed = Config::parse(&CONFIG.replace("review me", "not review")).unwrap();
        assert!(probes.matching(&changed).is_empty());
    }
}
