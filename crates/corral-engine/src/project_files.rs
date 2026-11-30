//! Read-only Git objects from a configured project, never from a caller-supplied repo path.
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result};
use rusqlite::{Error, ErrorCode, Transaction, TransactionBehavior};

use crate::Engine;
pub use corral_git::{FileTree, FileTreeEntry, FileTreeKind, MissingFileCommit};

pub struct ProjectFiles(PathBuf);

impl Engine {
    /// An unconfigured project is refused; `None` means its repository cannot be resolved.
    pub fn project_files(&self, project: &str) -> Result<Option<ProjectFiles>> {
        let settings = self.config.effective_project(project)?;
        Ok(self
            .root
            .join(settings.path)
            .canonicalize()
            .ok()
            .map(ProjectFiles))
    }

    /// Match retained handles to the checkout registered at launch, not just a path that
    /// may now name a different checkout. Legacy runs without a record are unverified.
    #[cfg(target_os = "linux")]
    pub fn matches_registered_checkout(
        &self,
        run: &crate::Run,
        directory: &std::fs::Metadata,
        git_pointer: &std::fs::Metadata,
    ) -> Result<bool> {
        use crate::takeover::identity::CheckoutIdentity;
        match std::fs::symlink_metadata(self.checkout_pin_revocation(run)) {
            Ok(_) => return Ok(false),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(error) => return Err(error).context("inspect task file pin revocation"),
        }
        Ok(CheckoutIdentity::load(&self.store, run)?
            .is_some_and(|identity| identity.matches_entries(directory, git_pointer)))
    }

    #[cfg(target_os = "linux")]
    fn checkout_pin_revocation(&self, run: &crate::Run) -> PathBuf {
        self.state_dir
            .join("locks")
            .join(format!("{}-{}.file-pin-revoked", run.task, run.id))
    }

    /// An external stop, reset or handoff cannot roll back with SQLite. Revoke the
    /// file identity when ending the old run, even if no process needs to stop or its
    /// successor fails to launch. The new run has its own identity.
    #[cfg(target_os = "linux")]
    pub(crate) fn revoke_checkout_pin(&self, store: &crate::Store, run: &crate::Run) -> Result<()> {
        use crate::takeover::identity::CheckoutIdentity;
        use std::{
            fs::{File, OpenOptions},
            io::ErrorKind,
            os::unix::fs::OpenOptionsExt as _,
        };

        if CheckoutIdentity::load(store, run)?.is_none() {
            return Ok(());
        }
        let marker = self.checkout_pin_revocation(run);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&marker)
        {
            Ok(_) => (),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => (),
            Err(error) => {
                return Err(error).context("revoke task file pin before ending its run");
            }
        }
        File::open(self.state_dir.join("locks"))
            .and_then(|directory| directory.sync_all())
            .context("persist task file pin revocation")
    }

    /// Reserve a short read against task lifecycle writes. A retry can reset the same
    /// checkout inode before committing its superseded run, which a WAL read snapshot
    /// alone would miss. Reserve the DB writer slot without writing to the database;
    /// ordinary edits do not take this slot. Do not queue behind a running transition.
    pub fn try_read_live_task_files<T>(&self, read: impl FnOnce() -> T) -> Result<Option<T>> {
        let conn = &self.store.connection;
        let timeout: i64 = conn
            .pragma_query_value(None, "busy_timeout", |row| row.get(0))
            .context("read checkout observation busy timeout")?;
        let timeout =
            u64::try_from(timeout).context("invalid checkout observation busy timeout")?;
        conn.busy_timeout(Duration::ZERO)
            .context("disable wait for checkout observation")?;
        let reservation = Transaction::new_unchecked(conn, TransactionBehavior::Immediate);
        conn.busy_timeout(Duration::from_millis(timeout))
            .context("restore engine busy timeout")?;
        let reservation = match reservation {
            Err(Error::SqliteFailure(error, _))
                if matches!(
                    error.code,
                    ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked
                ) =>
            {
                return Ok(None);
            }
            result => result.context("reserve task checkout observation")?,
        };
        let result = read();
        reservation
            .rollback()
            .context("release task checkout observation")?;
        Ok(Some(result))
    }
}

impl ProjectFiles {
    /// Canonical configured root, also used to authorize a project's dedicated worktree.
    pub fn repo(&self) -> &Path {
        &self.0
    }

    pub fn tip(&self, branch: Option<&str>) -> Result<Option<String>> {
        corral_git::file_tip(&self.0, branch)
    }

    pub fn tree(&self, sha: &str, directory: &str, recurse: bool) -> Result<Option<FileTree>> {
        corral_git::file_tree(&self.0, sha, directory, recurse)
    }

    pub fn entry(&self, sha: &str, path: &str) -> Result<Option<FileTreeEntry>> {
        corral_git::file_tree_entry(&self.0, sha, path)
    }

    pub fn blob(&self, oid: &str, max_bytes: usize) -> Result<Option<Vec<u8>>> {
        corral_git::file_blob(&self.0, oid, max_bytes)
    }
}
