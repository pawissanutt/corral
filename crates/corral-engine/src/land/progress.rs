use std::{path::Path, time::Instant};

use anyhow::{Context, Result};
use corral_git::CommandLease;
use serde_json::{Value, json};

use crate::{Actor, Engine, Run, events::EventKind};

impl Engine {
    pub(super) fn landing_phase(&self, worker: &Run, actor: Actor, detail: Value) -> Result<()> {
        self.store.transaction(|store| {
            self.event(
                store,
                Some(&worker.task),
                Some(&worker.id),
                EventKind::Landing,
                actor,
                detail,
            )
        })
    }

    pub(super) fn lock_landing_update(
        &self,
        worker: &Run,
        repo: &Path,
        target: &str,
        target_sha: &str,
        head: &str,
        actor: Actor,
    ) -> Result<(CommandLease, Option<u64>)> {
        let started = Instant::now();
        let (file, wait_ms) =
            match corral_git::try_landing_lock(repo)? {
                Some(file) => (file, None),
                None => {
                    self.landing_phase(worker, actor, json!({
                    "phase":"waiting_for_lock", "target":target, "target_sha":target_sha,
                    "candidate":head, "pid":std::process::id(), "holder_pid":holder_pid(repo),
                }))?;
                    let file = corral_git::landing_lock(repo)
                        .context("acquire repository landing lock")?;
                    (
                        file,
                        Some(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)),
                    )
                }
            };
        // Older Corral versions could arm this fence by running a gate under
        // the repository lock. Do not displace any such unfinished writer.
        #[cfg(target_os = "linux")]
        crate::gate_fences::require_held_closed(&file)?;
        Ok((CommandLease::hold(file), wait_ms))
    }
}

/// Best-effort and diagnostic only: the holder can exit or change immediately.
/// The kernel may not know a PID for an inherited open file description.
#[cfg(target_os = "linux")]
fn holder_pid(repo: &Path) -> Option<u32> {
    use std::{
        fs::{self, File},
        io::{BufRead as _, BufReader},
        os::unix::fs::MetadataExt as _,
    };

    let file = corral_git::git_common_dir(repo)
        .ok()?
        .join("corral-landing.lock");
    let metadata = fs::symlink_metadata(file).ok()?;
    let device = metadata.dev();
    let identity = format!(
        "{:02x}:{:02x}:{}",
        libc::major(device),
        libc::minor(device),
        metadata.ino()
    );
    BufReader::new(File::open("/proc/locks").ok()?)
        .lines()
        .map_while(Result::ok)
        .find_map(|line| {
            let mut fields = line.split_ascii_whitespace();
            fields.next()?; // Entry number.
            if fields.next()? != "FLOCK" || fields.nth(1)? != "WRITE" {
                return None;
            }
            let pid = fields.next()?;
            (fields.next()? == identity)
                .then(|| pid.parse::<u32>().ok())
                .flatten()
        })
}

#[cfg(not(target_os = "linux"))]
fn holder_pid(_repo: &Path) -> Option<u32> {
    None
}
