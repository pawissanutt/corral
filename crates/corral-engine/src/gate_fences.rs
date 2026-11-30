//! Durable admission fences for resource leases held by a Linux gate. The kernel
//! locks cover ordinary controller loss; these links also fail closed if the
//! supervisor is killed before leaving its tree-drained acknowledgement.
use std::{
    fs::{self, File},
    io,
    os::{fd::AsRawFd as _, unix::fs::symlink},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};

use crate::{
    gate_attempts::{lease_held, tree_unconfirmed},
    refuse,
};

fn fence_dir(lock: &Path) -> PathBuf {
    lock.with_extension("gate-fences")
}

fn lock_path(fd: std::os::fd::RawFd) -> Result<PathBuf> {
    fs::read_link(format!("/proc/self/fd/{fd}")).context("resolve held gate resource lease")
}

pub(crate) fn require_held_closed(lock: &File) -> Result<()> {
    require_closed(&lock_path(lock.as_raw_fd())?)
}

pub(crate) fn require_closed(lock: &Path) -> Result<()> {
    let entries = match fs::read_dir(fence_dir(lock)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error).context("inspect gate resource fences"),
    };
    for entry in entries {
        let link = entry.context("read gate resource fence entry")?.path();
        let path = match fs::read_link(&link) {
            Ok(path) => path,
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => return Err(err).context("read gate resource fence target"),
        };
        let drained = path.is_absolute()
            && path.join("tree.state").is_file()
            && lease_held(&path) == Some(false)
            && File::open(path.join("output.log")).is_ok_and(|log| log.try_lock_shared().is_ok())
            && !tree_unconfirmed(&path);
        if drained {
            // The runner no longer holds its lease, so it cannot reuse this
            // path to start another command. A missing proof is not assumed safe.
            let _ = fs::remove_file(link);
        } else {
            // The runner can finalize the row and remove its directory between
            // our readlink and lease probe. Normal completion removes the fence first.
            if fs::symlink_metadata(&link).is_err_and(|err| err.kind() == io::ErrorKind::NotFound) {
                continue;
            }
            return Err(refuse(
                "a gate command tree still holds this resource or cleanup is unconfirmed",
                vec![],
            ));
        }
    }
    Ok(())
}

pub(super) struct GateFences {
    path: PathBuf,
    links: Vec<PathBuf>,
}

impl GateFences {
    pub(super) fn arm(path: &Path) -> Result<Self> {
        let id = path.file_name().context("gate fence has no attempt ID")?;
        let mut guard = Self {
            path: path.to_owned(),
            links: Vec::new(),
        };
        let leases = corral_git::InheritedCommandLeases::duplicate_registered()?;
        for fd in leases.fds() {
            let lock = lock_path(fd)?;
            let Some(name) = lock.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let protected = name == "corral-landing.lock"
                || (name.starts_with("corral-T-") && name.ends_with(".checkout.lock"))
                || (name.starts_with("corral-landing-branch-") && name.ends_with(".lock"));
            if !protected {
                continue;
            }
            ensure!(
                lock.is_absolute(),
                "gate resource lease does not name an absolute path"
            );
            let dir = fence_dir(&lock);
            let link = dir.join(id);
            if guard.links.contains(&link) {
                continue;
            }
            fs::create_dir_all(&dir).context("create gate resource fence directory")?;
            symlink(path, &link).context("publish gate resource fence")?;
            guard.links.push(link);
        }
        Ok(guard)
    }
}

impl Drop for GateFences {
    fn drop(&mut self) {
        if !tree_unconfirmed(&self.path) {
            for link in &self.links {
                let _ = fs::remove_file(link);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_drain_acknowledgement_fences_resources_after_flocks_are_lost() {
        let dir = tempfile::tempdir().unwrap();
        let attempt = dir.path().join("gate-id");
        fs::create_dir(&attempt).unwrap();
        let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
        let state = |mark: char| {
            fs::write(attempt.join("tree.state"), format!("{mark}{}", boot.trim())).unwrap()
        };
        let runner = File::create(attempt.join("runner.lock")).unwrap();
        runner.lock().unwrap();
        let log = File::create(attempt.join("output.log")).unwrap();
        log.lock().unwrap();
        let checkout_path = dir.path().join("corral-T-1.checkout.lock");
        let checkout = File::create(&checkout_path).unwrap();
        checkout.lock_shared().unwrap();
        let checkout_guard = corral_git::CommandLease::hold(checkout.try_clone().unwrap());
        let landing_path = dir.path().join("corral-landing.lock");
        let landing = File::create(&landing_path).unwrap();
        landing.lock().unwrap();
        let landing_guard = corral_git::CommandLease::hold(landing.try_clone().unwrap());
        let fence = GateFences::arm(&attempt).unwrap();
        state('A');
        // Simulate loss of both owners with no drain acknowledgment, not just
        // controller loss, which the real descendant fixture exercises. Unlock
        // explicitly so incidental CLOEXEC copies in parallel tests don't race it.
        for file in [runner, log, checkout, landing] {
            file.unlock().unwrap();
        }
        drop((fence, checkout_guard, landing_guard));
        let second = File::open(&landing_path).unwrap();
        second.try_lock().unwrap();
        assert!(crate::as_refusal(&require_held_closed(&second).unwrap_err()).is_some());
        assert!(crate::as_refusal(&require_closed(&checkout_path).unwrap_err()).is_some());
        state('D');
        require_held_closed(&second).unwrap();
        require_closed(&checkout_path).unwrap();
    }
}
