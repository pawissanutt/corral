//! Platforms without the Linux subreaper keep ordinary gate execution, but cannot
//! actively stop a tree. A deadline is nonpassing; wait for the legacy writer lease.
use std::{
    fs::{File, TryLockError},
    io,
    path::Path,
    process::{Child, Command, ExitStatus},
};

use anyhow::{Context, Result};

pub(super) struct GateProcess {
    child: Child,
    status: Option<ExitStatus>,
    lease_probe: File,
}

pub(super) fn spawn(mut command: Command, log: &File, path: &Path) -> Result<GateProcess> {
    command.stdout(log.try_clone()?).stderr(log.try_clone()?);
    let path = path.join("writer.lock");
    let lease = File::create(&path).context("create gate writer lease")?;
    lease.lock().context("lock gate writer lease")?;
    let lease_probe = File::open(&path).context("open gate writer lease probe")?;
    let _lease = corral_git::CommandLease::hold(lease);
    // Keep the output lock alive as on pre-supervisor versions, so restart can
    // detect inherited writers even after the original runner is lost.
    let _log = corral_git::CommandLease::hold(log.try_clone()?);
    let _inherited = corral_git::inherit_command_leases(&mut command)?;
    let child = command.spawn().context("spawn gate command")?;
    Ok(GateProcess {
        child,
        status: None,
        lease_probe,
    })
}

impl GateProcess {
    pub(super) fn request_stop(&mut self) {}

    pub(super) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        if self.status.is_none() {
            self.status = self.child.try_wait()?;
        }
        if self.status.is_none() {
            return Ok(None);
        }
        match self.lease_probe.try_lock_shared() {
            Ok(()) => Ok(self.status),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }
}
