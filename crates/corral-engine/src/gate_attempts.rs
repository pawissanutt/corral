use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use corral_types::{GateAttempt, GateAttemptPage, GateAttemptState};
use jiff::Timestamp;
use rusqlite::params;
use serde::{Deserialize, Serialize};

#[cfg(not(target_os = "linux"))]
mod compat;
mod control;
mod log;

#[cfg(target_os = "linux")]
use crate::gate_process;
use control::Decision;
pub(crate) use control::GateStopped;
use log::{last_output, read_window};

use crate::{
    Actor, Check, CheckKind, CheckResult, Engine, Next, Op, Run, Store,
    artifacts::{ArtifactOwner, ArtifactTarget},
    checkout::Checkout,
    config::EffectiveProject,
    dispatch::worker::candidate::is_acp_worker,
    events::EventKind,
    refuse,
    store::encode,
};

pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS gate_attempts (
        seq INTEGER PRIMARY KEY,
        task TEXT NOT NULL REFERENCES tasks(id),
        id TEXT NOT NULL,
        document TEXT NOT NULL,
        UNIQUE(task, id)
    );
    CREATE INDEX IF NOT EXISTS gate_attempts_latest ON gate_attempts(task, seq);
    CREATE INDEX IF NOT EXISTS gate_attempts_log ON gate_attempts(task, json_extract(document, '$.check.log'));
    CREATE INDEX IF NOT EXISTS gate_attempts_candidate ON gate_attempts(task, json_extract(document, '$.run'), json_extract(document, '$.sha'), seq);
";

// Leave room for both the command and a failed check's notes in worst-case JSON.
const COMMAND_LIMIT: usize = 768;
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(1);
const STALE_SECONDS: i64 = 5;

#[derive(Serialize, Deserialize)]
struct StoredAttempt {
    #[serde(flatten)]
    attempt: GateAttempt,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    interrupted_end: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    decision: Option<Decision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    by: Option<Actor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    landing_base: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Progress {
    heartbeat: Timestamp,
    command: Option<String>,
    step: Option<u32>,
    #[serde(default)]
    command_started: Option<Timestamp>,
    #[serde(default)]
    command_deadline: Option<Timestamp>,
    #[serde(default)]
    cleanup_pending: bool,
}

impl Progress {
    fn apply(&self, attempt: &mut GateAttempt) {
        attempt.heartbeat = Some(self.heartbeat);
        attempt.command.clone_from(&self.command);
        attempt.step = self.step;
        attempt.command_started = self.command_started;
        attempt.command_deadline = self.command_deadline;
        attempt.cleanup_pending = self.cleanup_pending;
    }
}

struct GateRunner {
    attempt: GateAttempt,
    // Separate from stdout/stderr: a surviving gate child must not keep the lease alive.
    _lease: File,
    path: PathBuf,
    progress: Progress,
    published: Instant,
    timeout: Option<Timestamp>,
}

impl Engine {
    pub(crate) fn run_gate(
        &self,
        run: &Run,
        round: u32,
        project: Option<&EffectiveProject>,
        actor: Actor,
        effects_started: &mut bool,
    ) -> Result<Check> {
        self.run_gate_for_target(run, round, project, actor, effects_started, None)
    }

    pub(crate) fn run_gate_for_target(
        &self,
        run: &Run,
        round: u32,
        project: Option<&EffectiveProject>,
        actor: Actor,
        effects_started: &mut bool,
        landing_base: Option<&str>,
    ) -> Result<Check> {
        let _writer;
        let snapshot;
        let snapshot_run;
        let sha = if is_acp_worker(run) {
            let head = run.head_sha.clone().ok_or_else(|| {
                refuse(
                    "ACP gates require a submitted candidate; run done first",
                    vec![],
                )
            })?;
            snapshot = self.acp_candidate_snapshot(run, &head)?;
            snapshot_run = Some(Run {
                worktree: snapshot.path().to_owned(),
                ..run.clone()
            });
            head
        } else {
            self.require_worktree(run)?;
            // This run is resolved after waiting for the pipeline lock. Its repo can differ
            // from the one observed at operation admission.
            let checkout = Checkout::from_run(run)?;
            _writer = self.checkout_repo_writer(&checkout.repo, &run.task)?;
            snapshot_run = None;
            corral_git::rev_sha(&run.worktree, "HEAD").context("read gate HEAD")?
        };
        let run = snapshot_run.as_ref().unwrap_or(run);
        let steps = u32::try_from(project.map_or(0, |project| project.gate.len()))
            .context("too many gate commands")?;
        self.require_previous_gate_closed(&run.task)?;
        if actor == Actor::Auto {
            self.check_unattended_gate(run, &sha)?;
        }
        *effects_started = true;
        let (mut runner, mut log) =
            GateRunner::start(self, run, sha, round, steps, actor, landing_base)?;
        let commands = runner.commands(run, project, &mut log);
        let path = runner.path.clone();
        let proposed = runner
            .timeout
            .map_or(Decision::Complete, Decision::TimedOut);
        let decision = control::decide_gate(&path, proposed)?;
        if let Some((state, requested)) = decision.stop() {
            let notes = GateStopped::new(state, &runner.attempt.id, None).to_string();
            let _ = writeln!(log, "\n{notes}");
            runner.finish(state, last_output(&log));
            let by = if state == GateAttemptState::Cancelled {
                Actor::Owner
            } else {
                actor
            };
            let check = (|| {
                let blob = self.snapshot_gate_log(&path, || runner.beat())?;
                self.store_gate_result(&runner.attempt, blob, Some(notes), by, Some(requested))
            })()
            .map_err(|error| {
                anyhow::Error::new(GateStopped::new(state, &runner.attempt.id, None))
                    .context(format!("stop result pending: {error:#}"))
            })?;
            let _ = fs::remove_dir_all(&runner.path);
            return Err(GateStopped::new(state, &runner.attempt.id, check.log.as_deref()).into());
        }
        let result = (|| {
            let notes = commands?;
            let blob = self.snapshot_gate_log(&path, || runner.beat())?;
            ensure!(
                corral_git::rev_sha(&run.worktree, "HEAD").context("read HEAD after gate")?
                    == runner.attempt.sha,
                "HEAD changed while gate was running; run corral gate {} again",
                run.task
            );
            let state = if notes.is_none() {
                GateAttemptState::Passed
            } else {
                GateAttemptState::Failed
            };
            runner.finish(state, last_output(&log));
            self.store_gate_result(&runner.attempt, blob, notes, actor, None)
        })();
        match result {
            Ok(check) => {
                // The immutable artifact now backs this attempt's log read.
                let _ = fs::remove_dir_all(&runner.path);
                Ok(check)
            }
            Err(error) => {
                let _ = writeln!(log, "\nGate error: {error:#}");
                runner.finish(GateAttemptState::Error, last_output(&log));
                self.store
                    .transaction(|store| store.finish_gate_attempt(&runner.attempt))?;
                Err(error)
            }
        }
    }

    pub(crate) fn require_previous_gate_closed(&self, task: &str) -> Result<()> {
        // Settle an abandoned attempt before a retry replaces it on the board.
        let Some(attempt) = self.latest_gate_attempt(task)? else {
            return Ok(());
        };
        self.require_gate_log_idle(&attempt)
    }

    #[cfg(unix)]
    pub(crate) fn require_previous_gate_closed_read_only(&self, task: &str) -> Result<()> {
        if let Some(stored) = self.store.latest_stored_gate_attempt(task)? {
            let mut attempt = stored.attempt;
            if attempt.finished.is_none() {
                let path = self.gate_path(task, &attempt.id);
                let _launch = control::lock_launch(&path)?;
                attempt.cleanup_pending |= control::read_decision(&path)?
                    .or(stored.decision)
                    .and_then(Decision::stop)
                    .is_some();
            }
            self.require_gate_log_idle(&attempt)?;
        }
        Ok(())
    }

    fn require_gate_log_idle(&self, attempt: &GateAttempt) -> Result<()> {
        if attempt.check.is_some() {
            return Ok(());
        }
        if attempt.cleanup_pending {
            return Err(refuse(
                "the previous gate is awaiting cleanup or result persistence",
                vec![],
            ));
        }
        if tree_unconfirmed(&self.gate_path(&attempt.task, &attempt.id)) {
            return Err(refuse(
                "the previous gate command tree is not confirmed stopped",
                vec![],
            ));
        }
        let Some(log) = self.open_gate_log(attempt)? else {
            return Ok(());
        };
        // The command holds a separate inherited descriptor for this lock: ordinary
        // stdout/stderr redirection must not let a still-active command overlap a retry.
        match log.try_lock_shared() {
            Ok(()) => Ok(()),
            Err(TryLockError::WouldBlock) => Err(refuse(
                "the previous gate command is still active; retry after it exits",
                vec![Next::run(Op::Gate {
                    id: attempt.task.clone(),
                })],
            )),
            Err(TryLockError::Error(error)) => Err(error).context("probe previous gate writers"),
        }
    }

    fn snapshot_gate_log(&self, path: &Path, heartbeat: impl FnMut()) -> Result<(String, u64)> {
        let log = File::open(path.join("output.log")).context("open completed gate log")?;
        let bytes = log.metadata().context("stat completed gate log")?.len();
        self.prepare_gate_log(log, bytes, heartbeat)
    }

    fn store_gate_result(
        &self,
        attempt: &GateAttempt,
        blob: (String, u64),
        notes: Option<String>,
        actor: Actor,
        stop_requested: Option<Timestamp>,
    ) -> Result<Check> {
        let pass = attempt.state == GateAttemptState::Passed;
        let prefix = attempt.sha.get(..8).context("invalid gate SHA")?;
        let title = format!("gate-{prefix}-{}.log", attempt.id);
        self.store.transaction(|store| {
            // Concurrent observers may both discover a drained orphan. Only one
            // attaches its immutable log and records a check for the attempt.
            if let Some(check) = store
                .gate_attempt(&attempt.task, &attempt.id)?
                .and_then(|stored| stored.attempt.check)
            {
                return Ok(check);
            }
            let artifact = self.add_gate_log_in(
                store,
                ArtifactTarget {
                    owner: ArtifactOwner::Task(&attempt.task),
                    run: Some(&attempt.run),
                    actor,
                    replaces: None,
                    note: Default::default(),
                },
                blob,
                &title,
            )?;
            let check = Check {
                task: attempt.task.clone(),
                kind: CheckKind::Gate,
                key: attempt.sha.clone(),
                result: if pass {
                    CheckResult::Pass
                } else {
                    CheckResult::Fail
                },
                notes,
                log: Some(artifact.reference()),
                by: actor,
                at: Timestamp::now(),
                round: Some(attempt.round),
                run: Some(attempt.run.clone()),
            };
            let finished = GateAttempt {
                check: Some(check.clone()),
                ..attempt.clone()
            };
            store.finish_gate_attempt(&finished)?;
            store.insert_check(&check)?;
            let mut event = serde_json::to_value(&check).context("encode gate event")?;
            event["attempt_id"] = attempt.id.clone().into();
            event["state"] = serde_json::to_value(attempt.state).context("encode gate state")?;
            if let Some(at) = stop_requested {
                event["stop_requested_at"] =
                    serde_json::to_value(at).context("encode gate stop time")?;
            }
            self.event(
                store,
                Some(&attempt.task),
                Some(&attempt.run),
                EventKind::Gate,
                actor,
                event,
            )?;
            Ok(check)
        })
    }

    pub fn latest_gate_attempt(&self, task: &str) -> Result<Option<GateAttempt>> {
        self.store
            .latest_stored_gate_attempt(task)?
            .map(|attempt| self.observe_gate(attempt).map(|observed| observed.attempt))
            .transpose()
    }

    /// A selector can only address an attempt registered under the specified task.
    /// Offsets are exclusive byte boundaries, not paths or line numbers.
    pub fn gate_attempt_page(
        &self,
        task: &str,
        attempt: &str,
        before: Option<u64>,
    ) -> Result<Option<GateAttemptPage>> {
        let Some(stored) = self.store.gate_attempt(task, attempt)? else {
            return Ok(None);
        };
        let mut stored = self.observe_gate(stored)?;
        let mut log = self.open_gate_log(&stored.attempt)?;
        // Completion may have removed the live file between observation and open.
        if log.is_none()
            && stored.attempt.finished.is_none()
            && let Some(finished) = self.store.gate_attempt(task, attempt)?
            && finished.attempt.finished.is_some()
        {
            log = self.open_gate_log(&finished.attempt)?;
            stored = finished;
        }
        let (start, end, total, text) = log.map_or_else(
            || Ok((0, 0, 0, String::new())),
            |log| read_window(log, before, stored.interrupted_end),
        )?;
        Ok(Some(GateAttemptPage {
            attempt: stored.attempt,
            start,
            end,
            total,
            text,
        }))
    }

    fn open_gate_log(&self, attempt: &GateAttempt) -> Result<Option<File>> {
        if let Some(reference) = attempt
            .check
            .as_ref()
            .and_then(|check| check.log.as_deref())
        {
            let artifact = self.require_artifact(reference)?;
            return self.open_artifact_blob(&artifact).map(Some);
        }
        match File::open(
            self.gate_path(&attempt.task, &attempt.id)
                .join("output.log"),
        ) {
            Ok(file) => Ok(Some(file)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).context("open live gate log"),
        }
    }

    fn gate_path(&self, task: &str, id: &str) -> PathBuf {
        self.state_dir
            .join("runs")
            .join(task)
            .join("gates")
            .join(id)
    }

    fn observe_gate(&self, mut stored: StoredAttempt) -> Result<StoredAttempt> {
        if stored.attempt.finished.is_some() {
            return Ok(stored);
        }
        let path = self.gate_path(&stored.attempt.task, &stored.attempt.id);
        let alive = lease_held(&path);
        // An owner may have admitted cancellation just before the runner died.
        // Read the decision after that short filesystem critical section ends.
        let launch = if alive == Some(false) {
            control::lock_launch(&path)?
        } else {
            None
        };
        if alive != Some(true)
            && let Some(latest) = self
                .store
                .gate_attempt(&stored.attempt.task, &stored.attempt.id)?
        {
            // A normal exit publishes its result before releasing its lease.
            stored = latest;
            if stored.attempt.finished.is_some() {
                return Ok(stored);
            }
        }
        let decision = control::read_decision(&path)?.or(stored.decision);
        drop(launch);
        let attempt = &mut stored.attempt;
        if let Some(progress) = read_progress(&path) {
            progress.apply(attempt);
        }
        let log = File::open(path.join("output.log")).ok();
        attempt.last_output = log.as_ref().and_then(last_output);
        let now = Timestamp::now();
        let fresh = attempt
            .heartbeat
            .is_some_and(|at| now.as_second().saturating_sub(at.as_second()) < STALE_SECONDS);
        let stop = decision.and_then(Decision::stop);
        attempt.cleanup_pending |= stop.is_some();
        attempt.can_cancel = cfg!(target_os = "linux")
            && alive == Some(true)
            && decision.is_none()
            && !attempt.cleanup_pending;
        attempt.state = if alive == Some(true) && fresh {
            GateAttemptState::Running
        } else {
            GateAttemptState::Stale
        };
        if alive != Some(false) {
            return Ok(stored);
        }
        // After runner loss, a distinct descriptor in the command supervisor keeps
        // the log lease until the entire tree has drained. Do not settle early.
        if log
            .as_ref()
            .is_some_and(|file| file.try_lock_shared().is_err())
            || tree_unconfirmed(&path)
        {
            attempt.cleanup_pending = true;
            return Ok(stored);
        }
        let read_only = self
            .store
            .connection
            .is_readonly("main")
            .context("read gate store mode")?;
        if let Some(stop) = stop {
            if !read_only {
                self.reconcile_stopped_gate(&mut stored, &path, stop, now)?;
            }
            return Ok(stored);
        }
        attempt.state = GateAttemptState::Interrupted;
        attempt.finished = Some(now);
        attempt.cleanup_pending = false;
        stored.interrupted_end = Some(
            log.and_then(|file| file.metadata().ok())
                .map_or(0, |m| m.len()),
        );
        if !read_only {
            let observed = self.store.record_gate_interruption(stored)?;
            // Older runners wrote cancellation to SQLite. If their decision
            // won the CAS, re-observe it instead of allowing a retry.
            if observed.attempt.finished.is_none() {
                return self.observe_gate(observed);
            }
            return Ok(observed);
        }
        Ok(stored)
    }
}

impl Store {
    /// Landing gates also pin their integration base, even if a different base
    /// happens to produce the same candidate SHA. Legacy/ordinary gates are SHA-only.
    pub(crate) fn gate_landing_base(&self, check: &Check) -> Result<Option<String>> {
        self.connection
            .query_row(
                "SELECT (SELECT json_extract(document,'$.landing_base') FROM gate_attempts
             WHERE task=?1 AND json_extract(document,'$.check.log')=?2)",
                params![check.task, check.log],
                |row| row.get(0),
            )
            .context("read landing gate's pinned base")
    }

    fn latest_stored_gate_attempt(&self, task: &str) -> Result<Option<StoredAttempt>> {
        self.optional_document(
            "SELECT document FROM gate_attempts WHERE task=?1 ORDER BY seq DESC LIMIT 1",
            [task],
        )
    }

    fn gate_attempt(&self, task: &str, id: &str) -> Result<Option<StoredAttempt>> {
        self.optional_document(
            "SELECT document FROM gate_attempts WHERE task=?1 AND id=?2",
            params![task, id],
        )
    }

    fn record_gate_interruption(&self, stored: StoredAttempt) -> Result<StoredAttempt> {
        let attempt = &stored.attempt;
        let updated = self
            .connection
            .execute(
                "UPDATE gate_attempts SET document=?3 WHERE task=?1 AND id=?2
                AND json_extract(document, '$.finished') IS NULL
                AND json_extract(document, '$.decision.cancelled') IS NULL
                AND json_extract(document, '$.decision.timed_out') IS NULL",
                params![attempt.task, attempt.id, encode(&stored)?],
            )
            .context("record observed gate interruption")?;
        if updated == 0 {
            return self
                .gate_attempt(&attempt.task, &attempt.id)?
                .context("gate attempt disappeared");
        }
        Ok(stored)
    }

    fn finish_gate_attempt(&self, attempt: &GateAttempt) -> Result<()> {
        self.connection
            .execute(
                "UPDATE gate_attempts SET document=json_set(?3, '$.landing_base',
                    json_extract(document, '$.landing_base')) WHERE task=?1 AND id=?2",
                params![attempt.task, attempt.id, encode(attempt)?],
            )
            .context("finish gate attempt")?;
        Ok(())
    }
}

impl GateRunner {
    fn start(
        engine: &Engine,
        run: &Run,
        sha: String,
        round: u32,
        steps: u32,
        by: Actor,
        landing_base: Option<&str>,
    ) -> Result<(Self, File)> {
        let parent = engine.gate_path(&run.task, "");
        fs::create_dir_all(&parent).context("create gate attempts directory")?;
        let dir = tempfile::Builder::new()
            .prefix("gate-")
            .rand_bytes(16)
            .tempdir_in(parent)
            .context("allocate unique gate attempt")?;
        let path = dir.path().to_owned();
        let id = path
            .file_name()
            .and_then(|name| name.to_str())
            .context("read gate attempt id")?;
        File::create(path.join("launch.lock")).context("create gate launch lock")?;
        control::write_decision(&path, None)?;
        let lease = File::create(path.join("runner.lock")).context("create gate runner lease")?;
        lease.lock().context("acquire gate runner lease")?;
        let log = OpenOptions::new()
            .create_new(true)
            .append(true)
            .open(path.join("output.log"))
            .context("create gate log")?;
        log.lock().context("lock gate output for command writers")?;
        let started = Timestamp::now();
        let mut runner = Self {
            attempt: GateAttempt {
                id: id.to_owned(),
                task: run.task.clone(),
                run: run.id.clone(),
                sha,
                round,
                started,
                heartbeat: None,
                last_output: None,
                command: None,
                step: None,
                command_started: None,
                command_deadline: None,
                cleanup_pending: false,
                can_cancel: false,
                steps,
                state: GateAttemptState::Running,
                finished: None,
                check: None,
            },
            _lease: lease,
            path,
            progress: Progress {
                heartbeat: started,
                command: None,
                step: None,
                command_started: None,
                command_deadline: None,
                cleanup_pending: false,
            },
            published: Instant::now(),
            timeout: None,
        };
        runner.publish()?;
        let stored = StoredAttempt {
            attempt: runner.attempt.clone(),
            interrupted_end: None,
            decision: None,
            by: Some(by),
            landing_base: landing_base.map(str::to_owned),
        };
        engine
            .store
            .connection
            .execute(
                "INSERT INTO gate_attempts(task, id, document) VALUES(?1, ?2, ?3)",
                params![run.task, runner.attempt.id, encode(&stored)?],
            )
            .context("start gate attempt")?;
        let _ = dir.keep();
        Ok((runner, log))
    }

    fn finish(&mut self, state: GateAttemptState, last_output: Option<Timestamp>) {
        self.progress.apply(&mut self.attempt);
        self.attempt.cleanup_pending = false;
        self.attempt.state = state;
        self.attempt.finished = Some(Timestamp::now());
        self.attempt.last_output = last_output;
    }

    fn publish(&mut self) -> Result<()> {
        let mut update =
            tempfile::NamedTempFile::new_in(&self.path).context("stage gate heartbeat")?;
        let now = Timestamp::now();
        let mut progress = self.progress.clone();
        progress.heartbeat = now;
        serde_json::to_writer(&mut update, &progress).context("encode gate heartbeat")?;
        update
            .persist(self.path.join("progress.json"))
            .map_err(|err| err.error)
            .context("publish gate heartbeat")?;
        self.progress = progress;
        self.published = Instant::now();
        Ok(())
    }

    fn beat(&mut self) {
        if self.published.elapsed() >= HEARTBEAT_INTERVAL {
            // A failed observation write cannot change the shell's gate result.
            self.published = Instant::now();
            let _ = self.publish();
        }
    }

    fn commands(
        &mut self,
        run: &Run,
        project: Option<&EffectiveProject>,
        log: &mut File,
    ) -> Result<Option<String>> {
        if let Some(project) = project {
            for (index, line) in project.gate.iter().enumerate() {
                if control::read_decision(&self.path)?.is_some() {
                    break;
                }
                self.progress.command = Some(command_title(line));
                self.progress.step =
                    Some(u32::try_from(index + 1).context("gate step index overflow")?);
                let started = Instant::now();
                let wall = Timestamp::now();
                self.progress.command_started = Some(wall);
                self.progress.command_deadline = Some(
                    wall.checked_add(jiff::SignedDuration::from_secs(i64::from(
                        project.gate_timeout_seconds,
                    )))
                    .context("calculate gate command deadline")?,
                );
                self.publish()?;
                let Some(status) = self.run_command(run, project, log, line, started)? else {
                    break;
                };
                if !status.success() {
                    writeln!(log, "\n{status}").context("write gate failure to log")?;
                    return Ok(Some(command_title(line)));
                }
            }
        }
        Ok(None)
    }

    fn run_command(
        &mut self,
        run: &Run,
        project: &EffectiveProject,
        mut log: &File,
        line: &str,
        started: Instant,
    ) -> Result<Option<ExitStatus>> {
        let mut command = Command::new("sh");
        command
            .args(["-c", line])
            .current_dir(&run.worktree)
            .envs(&project.env)
            .stdin(Stdio::null());
        if is_acp_worker(run) {
            for key in std::env::vars_os()
                .map(|(key, _)| key)
                .chain(project.env.keys().map(std::ffi::OsString::from))
            {
                let bytes = key.as_encoded_bytes();
                if bytes.starts_with(b"CORRAL_") || bytes.starts_with(b"GIT_") {
                    command.env_remove(key);
                }
            }
        }
        let launch = control::lock_launch(&self.path)?.context("gate launch lock disappeared")?;
        if control::read_decision(&self.path)?.is_some() {
            return Ok(None);
        }
        writeln!(log, "$ {line}").context("write gate command to log")?;
        #[cfg(target_os = "linux")]
        let fences;
        #[cfg(target_os = "linux")]
        let process = {
            let mut tree = OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .open(self.path.join("tree.state"))
                .context("open gate command tree state")?;
            tree.write_all(format!("0{}", linux_boot_id()?).as_bytes())
                .context("write gate command boot identity")?;
            fences = crate::gate_fences::GateFences::arm(&self.path)?;
            gate_process::spawn(command, log, &tree)
        };
        #[cfg(not(target_os = "linux"))]
        let process = compat::spawn(command, log, &self.path);
        drop(launch);
        let mut child =
            process.with_context(|| format!("run gate line {:?}", command_title(line)))?;
        #[cfg(target_os = "linux")]
        let _fences = fences;
        let limit = Duration::from_secs(u64::from(project.gate_timeout_seconds));
        let mut failure = None;
        let mut stopping = false;
        loop {
            if !stopping {
                let decision = if started.elapsed() >= limit {
                    let at = Timestamp::now();
                    self.timeout = Some(at);
                    control::decide_gate(&self.path, Decision::TimedOut(at)).map(Some)
                } else {
                    control::read_decision(&self.path)
                };
                match decision {
                    Ok(decision) => stopping = decision.and_then(Decision::stop).is_some(),
                    Err(error) => {
                        failure = Some(error);
                        stopping = true;
                    }
                }
                if stopping {
                    child.request_stop();
                    self.progress.cleanup_pending = true;
                    self.beat();
                }
            }
            match child.try_wait().context("wait for gate command tree") {
                Ok(Some(status)) => {
                    self.progress.cleanup_pending = false;
                    return failure.map_or_else(|| Ok((!stopping).then_some(status)), Err);
                }
                Ok(None) => (),
                Err(error) => {
                    failure.get_or_insert(error);
                    stopping = true;
                    child.request_stop();
                    self.progress.cleanup_pending = true;
                }
            }
            self.beat();
            thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(target_os = "linux")]
fn linux_boot_id() -> Result<String> {
    Ok(fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .context("read Linux boot identity")?
        .trim()
        .to_owned())
}

pub(crate) fn tree_unconfirmed(path: &Path) -> bool {
    let marker = path.join("tree.state");
    match fs::symlink_metadata(&marker) {
        Ok(meta) if meta.is_file() => (),
        // Legacy attempts depended on the inherited log lock. A new attempt has
        // no marker until its first command is ready to spawn.
        Err(error) if error.kind() == io::ErrorKind::NotFound => return false,
        _ => return true,
    }
    let mut state = String::new();
    if File::open(&marker)
        .and_then(|file| file.take(128).read_to_string(&mut state))
        .is_err()
    {
        return true;
    }
    match state.as_bytes().first() {
        None | Some(b'0' | b'D') => false,
        // Only a valid marker from a previous boot can be treated as drained.
        #[cfg(target_os = "linux")]
        Some(b'A') => {
            let boot = &state[1..];
            !linux_boot_id().is_ok_and(|current| boot.len() == current.len() && boot != current)
        }
        _ => true,
    }
}

fn command_title(line: &str) -> String {
    if line.len() <= COMMAND_LIMIT {
        line.to_owned()
    } else {
        format!("{}…", &line[..line.floor_char_boundary(COMMAND_LIMIT)])
    }
}

pub(crate) fn lease_held(path: &Path) -> Option<bool> {
    let lease = File::open(path.join("runner.lock")).ok()?;
    match lease.try_lock_shared() {
        Ok(()) => Some(false),
        Err(TryLockError::WouldBlock) => Some(true),
        Err(TryLockError::Error(_)) => None,
    }
}

fn read_progress(path: &Path) -> Option<Progress> {
    let file = File::open(path.join("progress.json")).ok()?;
    serde_json::from_reader(file.take(8 * 1024)).ok()
}
