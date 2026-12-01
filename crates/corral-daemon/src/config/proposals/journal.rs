//! Private, bounded proposal journal. The file lock is held only while handling an RPC.
use std::{
    fs::File,
    io::{Read, Write},
    os::unix::fs::MetadataExt,
};

use rustix::{
    fs::{AtFlags, Mode, OFlags, open, openat, renameat, unlinkat},
    io::Errno,
};

use super::*;

pub(super) const JOURNAL: &str = ".config-proposals-v1.json";
const LOCK: &str = ".config-proposals.lock";
const STAGED: &str = ".config-proposals-staged";
const MAX_BYTES: u64 = 8 * 1024 * 1024;
const SAFE_OPEN: OFlags = OFlags::NOFOLLOW
    .union(OFlags::NONBLOCK)
    .union(OFlags::CLOEXEC);
const PRIVATE: Mode = Mode::RUSR.union(Mode::WUSR);
const DIRECTORY: OFlags = OFlags::RDONLY.union(OFlags::DIRECTORY).union(SAFE_OPEN);

pub(super) struct Journal {
    pub(super) dir: PathBuf,
    pub(super) records: Vec<Record>,
    directory: File,
    workspace: [u64; 4],
    lock: File,
}

#[derive(Serialize, Deserialize)]
struct Saved<R> {
    workspace: [u64; 4],
    records: R,
}

impl Journal {
    pub(super) fn open(dir: PathBuf) -> Result<Self> {
        let root_path = dir
            .parent()
            .context("missing config proposal workspace path")?;
        let name = dir
            .file_name()
            .context("missing config proposal directory name")?;
        let root = File::from(
            open(root_path, DIRECTORY, Mode::empty()).context("open config proposal workspace")?,
        );
        let root_metadata = root
            .metadata()
            .context("inspect config proposal workspace")?;
        let directory = File::from(
            openat(&root, name, DIRECTORY, Mode::empty())
                .context("open config proposal directory")?,
        );
        let metadata = directory
            .metadata()
            .context("inspect config proposal directory")?;
        let lock = File::from(
            openat(
                &directory,
                LOCK,
                OFlags::WRONLY | OFlags::CREATE | SAFE_OPEN,
                PRIVATE,
            )
            .context("open config proposal lock")?,
        );
        ensure!(lock.metadata()?.is_file(), "invalid config proposal lock");
        lock.lock().context("lock config proposal journal")?;
        let mut journal = Self {
            dir,
            records: Vec::new(),
            directory,
            workspace: [
                root_metadata.dev(),
                root_metadata.ino(),
                metadata.dev(),
                metadata.ino(),
            ],
            lock,
        };
        journal.reload()?;
        Ok(journal)
    }

    pub(super) fn reload(&mut self) -> Result<()> {
        let file = match openat(
            &self.directory,
            JOURNAL,
            OFlags::RDONLY | SAFE_OPEN,
            Mode::empty(),
        ) {
            Ok(file) => File::from(file),
            Err(Errno::NOENT) => {
                self.records.clear();
                return Ok(());
            }
            Err(error) => return Err(error).context("open config proposal journal"),
        };
        ensure!(
            file.metadata()?.is_file(),
            "invalid config proposal journal"
        );
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .context("read config proposal journal")?;
        ensure!(
            bytes.len() as u64 <= MAX_BYTES,
            "oversized config proposal journal"
        );
        let saved: Saved<Vec<Record>> = serde_json::from_slice(&bytes)
            .map_err(|_| anyhow!("invalid config proposal journal"))?;
        // Copying a journal into another state directory cannot import its authority.
        self.records = if saved.workspace == self.workspace {
            saved.records
        } else {
            Vec::new()
        };
        ensure!(
            self.records.len() <= RETAINED_MAX,
            "too many config proposal records"
        );
        // Before acting on a previously visible disarm, make it durable even if a
        // previous persist returned an error after the journal rename.
        self.sync_dir()
    }

    pub(super) fn save(&self) -> Result<()> {
        let bytes = serde_json::to_vec(&Saved {
            workspace: self.workspace,
            records: &self.records,
        })
        .context("encode config proposal journal")?;
        ensure!(
            bytes.len() as u64 <= MAX_BYTES,
            refuse("config proposal journal is full; try again later", vec![])
        );
        self.unlink_stage()?;
        let mut temp = File::from(
            openat(
                &self.directory,
                STAGED,
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | SAFE_OPEN,
                PRIVATE,
            )
            .context("stage config proposal journal")?,
        );
        let result = (|| -> Result<()> {
            temp.write_all(&bytes)
                .context("write config proposal journal")?;
            temp.sync_all().context("sync config proposal journal")?;
            renameat(&self.directory, STAGED, &self.directory, JOURNAL)
                .context("publish config proposal journal")?;
            self.sync_dir()
        })();
        if result.is_err() {
            let _ = self.unlink_stage();
        }
        result
    }

    fn unlink_stage(&self) -> Result<()> {
        match unlinkat(&self.directory, STAGED, AtFlags::empty()) {
            Ok(()) | Err(Errno::NOENT) => Ok(()),
            Err(error) => Err(error).context("clean up staged config proposal journal"),
        }
    }

    fn sync_dir(&self) -> Result<()> {
        self.directory
            .sync_all()
            .context("sync config proposal journal directory")
    }

    pub(super) fn index(&self, id: &str) -> Result<usize> {
        ensure!(
            id.len() == 32 && id.bytes().all(|b| b"0123456789abcdef".contains(&b)),
            "invalid: expected a config proposal ID"
        );
        Ok(self
            .records
            .iter()
            .position(|row| row.id == id)
            .ok_or(NotFound)?)
    }

    pub(super) fn prune(&mut self, now: i64) -> Result<()> {
        let mut dropped = false;
        for index in (0..self.records.len()).rev() {
            if now.saturating_sub(self.records[index].expires) < RETENTION_SECS {
                continue;
            }
            self.observe(index, now)?;
            self.records.remove(index);
            dropped = true;
        }
        if dropped {
            self.save()?;
        }
        Ok(())
    }

    pub(super) fn observe(&mut self, index: usize, now: i64) -> Result<&Record> {
        let record = &mut self.records[index];
        let mut changed = false;
        if let Phase::Armed { witness, owner } = &record.phase {
            match set::proposal_published(&self.dir, &record.preview.file, &record.id, witness)? {
                Some(true) => record.finish(ProposalState::Saved, Some(owner.clone())),
                Some(false) => record.phase = Phase::Pending,
                None => {
                    record.phase = Phase::Unconfirmed {
                        owner: owner.clone(),
                    }
                }
            }
            changed = true;
        }
        if record.pending() {
            if now >= record.expires {
                record.finish(ProposalState::Expired, None);
                changed = true;
            } else {
                let (files, base) = read_base(&self.dir)?;
                let revision = set::revision(&files);
                if base != record.base_snapshot
                    || revision != record.base_revision
                    || saved_generation(&self.dir, &revision)? != record.base_generation
                {
                    record.finish(ProposalState::Stale, None);
                    changed = true;
                }
            }
        }
        if changed {
            self.save()?;
        }
        let record = &self.records[index];
        if !matches!(record.phase, Phase::Unconfirmed { .. }) {
            // The marker contains a raw config file. Only remove it after the
            // outcome, or disarming an unpublished attempt, is durable.
            let cleanup = set::discard_proposal_temp(&self.dir, &record.preview.file, &record.id);
            if record.pending() {
                // A new attempt uses this same hidden filename.
                cleanup?;
            }
        }
        Ok(record)
    }
}

impl Drop for Journal {
    fn drop(&mut self) {
        let _ = self.lock.unlock();
    }
}
