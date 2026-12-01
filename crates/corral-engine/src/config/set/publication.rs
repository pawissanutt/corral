use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::{ConfigFile, FileChange};

/// Workspace and file identities from the same read as a proposal's content revision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalBase {
    root: Identity,
    state: Identity,
    fragments: Option<FileStamp>,
    files: Vec<FileStamp>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct FileStamp {
    identity: Identity,
    ctime: (i64, i64),
    mtime: (i64, i64),
}

/// Durable identities of the two files in a proposal exchange. Persist this before publication.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PublicationWitness {
    id: String,
    file: String,
    root: Identity,
    state: Identity,
    destination: Identity,
    staged: Identity,
    original: Identity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Identity {
    dev: u64,
    ino: u64,
}

#[cfg(unix)]
pub(super) use unix::{Candidate, Proposal, open_fragments, open_state};
#[cfg(unix)]
pub use unix::{discard_proposal_temp, proposal_published, read_proposal_base, write_proposal};

#[cfg(not(unix))]
pub fn read_proposal_base(_state_dir: &Path) -> Result<(Vec<ConfigFile>, ProposalBase)> {
    anyhow::bail!("reading a configuration proposal base requires a supported Unix host")
}

#[cfg(not(unix))]
pub fn write_proposal(
    _state_dir: &Path,
    _expected_revision: &str,
    _base: &ProposalBase,
    _change: &FileChange,
    _id: &str,
    _arm: impl FnOnce(PublicationWitness) -> Result<()>,
    _before_exchange: impl FnOnce() -> Result<()>,
) -> Result<String> {
    anyhow::bail!("saving a configuration set requires a supported Unix host")
}

#[cfg(not(unix))]
pub fn proposal_published(
    _state_dir: &Path,
    _file: &str,
    _id: &str,
    _witness: &PublicationWitness,
) -> Result<Option<bool>> {
    anyhow::bail!("recovering a configuration proposal requires a supported Unix host")
}

#[cfg(not(unix))]
pub fn discard_proposal_temp(_state_dir: &Path, _file: &str, _id: &str) -> Result<()> {
    anyhow::bail!("discarding a configuration proposal requires a supported Unix host")
}

#[cfg(unix)]
mod unix {
    use std::{
        fs::{File, Metadata},
        io::Write,
        os::unix::fs::MetadataExt,
    };

    use anyhow::{Context, ensure};
    use rustix::{
        fd::OwnedFd,
        fs::{AtFlags, FileType, Mode, OFlags, Stat, open, openat, statat, unlinkat},
        io::Errno,
    };

    use super::{
        super::{MAIN, StaleRevision, disk, revision, valid_name},
        *,
    };

    const DIR: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::CLOEXEC)
        .union(OFlags::NOFOLLOW);

    pub(in crate::config::set) fn open_state(state_dir: &Path) -> Result<File> {
        open(state_dir, DIR, Mode::empty())
            .map(File::from)
            .with_context(|| format!("open configuration directory {}", state_dir.display()))
    }

    pub(in crate::config::set) fn open_fragments(state: &File) -> Result<Option<File>> {
        match openat(state, "config", DIR, Mode::empty()) {
            Ok(fd) => Ok(Some(File::from(fd))),
            Err(Errno::NOENT) => Ok(None),
            Err(error) => Err(error).context("open config/ as a real directory"),
        }
    }

    /// Read the configuration and its proposal-only freshness stamp from one disk snapshot.
    pub fn read_proposal_base(state_dir: &Path) -> Result<(Vec<ConfigFile>, ProposalBase)> {
        let dirs =
            Directories::open(state_dir, MAIN)?.context("missing config proposal workspace")?;
        let snapshot = disk::Snapshot::read(&dirs.state, Path::new(MAIN))?;
        let base = ProposalBase::from_snapshot(&dirs.root, &dirs.state, &snapshot)?;
        Ok((snapshot.files, base))
    }

    /// Exchange one existing file with a staged replacement. `arm` must persist the witness.
    /// `before_exchange` runs under the save lock, after arming and the final snapshot checks.
    /// The hidden marker stays intact if either callback returns an error.
    pub fn write_proposal(
        state_dir: &Path,
        expected_revision: &str,
        base: &ProposalBase,
        change: &FileChange,
        id: &str,
        arm: impl FnOnce(PublicationWitness) -> Result<()>,
        before_exchange: impl FnOnce() -> Result<()>,
    ) -> Result<String> {
        ensure!(
            cfg!(any(
                target_os = "linux",
                target_os = "android",
                target_vendor = "apple"
            )),
            "publishing a configuration proposal requires atomic file exchange"
        );
        validate_target(&change.name, id)?;
        ensure!(
            change.text.is_some(),
            "a proposal cannot delete configuration"
        );
        let proposal = Proposal {
            id,
            file: &change.name,
            base,
            arm: Box::new(arm),
            before_exchange: Box::new(before_exchange),
        };
        disk::save(
            state_dir,
            expected_revision,
            std::slice::from_ref(change),
            None,
            Some(proposal),
        )
    }

    /// Recover a witness while no other attempt for this ID is active. The hidden marker
    /// must be the exchanged original (`Some(true)`) or the staged candidate (`Some(false)`).
    /// Missing or unrecognized evidence returns `None`.
    pub fn proposal_published(
        state_dir: &Path,
        file: &str,
        id: &str,
        witness: &PublicationWitness,
    ) -> Result<Option<bool>> {
        validate_target(file, id)?;
        ensure!(
            witness.id == id && witness.file == file,
            "publication witness belongs to a different proposal or file"
        );
        let Some(dirs) = witness.open_dirs(state_dir)? else {
            return Ok(None);
        };
        let Some(marker) = marker_stat(&dirs.state, &temp_name(id))?
            .as_ref()
            .and_then(Identity::regular)
        else {
            return Ok(None);
        };
        let published = if marker == witness.original {
            // The original writer might have failed after the exchange but before syncing it.
            dirs.sync()?;
            true
        } else if marker == witness.staged {
            false
        } else {
            return Ok(None);
        };
        Ok(witness.open_dirs(state_dir)?.map(|_| published))
    }

    /// Remove only the hidden marker for an unarmed, disarmed, or saved attempt. The caller
    /// must have durably resolved the witness and excluded concurrent attempts for this ID.
    pub fn discard_proposal_temp(state_dir: &Path, file: &str, id: &str) -> Result<()> {
        validate_target(file, id)?;
        let Some(dirs) = Directories::open(state_dir, MAIN)? else {
            return Ok(());
        };
        let dir = dirs.state;
        let name = temp_name(id);
        if let Some(stat) = marker_stat(&dir, &name)? {
            ensure!(
                Identity::regular(&stat).is_some(),
                "configuration proposal marker is not a regular file"
            );
            unlinkat(&dir, name.as_str(), AtFlags::empty())
                .context("discard configuration proposal marker")?;
            dir.sync_all()
                .context("sync discarded configuration proposal marker")?;
        }
        Ok(())
    }

    fn validate_target(file: &str, id: &str) -> Result<()> {
        ensure!(valid_name(file), "invalid configuration file name {file:?}");
        ensure!(
            id.len() == 32
                && id
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "invalid configuration proposal ID"
        );
        Ok(())
    }

    fn temp_name(id: &str) -> String {
        format!(".proposal-{id}.tmp")
    }

    fn marker_stat(dir: &File, name: &str) -> Result<Option<Stat>> {
        match statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(stat) => Ok(Some(stat)),
            Err(Errno::NOENT) => Ok(None),
            Err(error) => Err(error).context("inspect configuration proposal marker"),
        }
    }

    impl Identity {
        fn from_directory(dir: &File) -> Result<Self> {
            let meta = dir
                .metadata()
                .context("inspect configuration directory identity")?;
            Ok(Self::of(&meta))
        }

        fn of(meta: &Metadata) -> Self {
            Self {
                dev: meta.dev(),
                ino: meta.ino(),
            }
        }

        #[allow(clippy::unnecessary_cast)] // The stat field types vary by OS.
        fn regular(stat: &Stat) -> Option<Self> {
            (FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile).then_some(Self {
                dev: stat.st_dev as u64,
                ino: stat.st_ino as u64,
            })
        }
    }

    impl FileStamp {
        fn of(meta: &Metadata) -> Self {
            Self {
                identity: Identity::of(meta),
                ctime: (meta.ctime(), meta.ctime_nsec()),
                mtime: (meta.mtime(), meta.mtime_nsec()),
            }
        }
    }

    impl ProposalBase {
        fn from_snapshot(root: &File, state: &File, snapshot: &disk::Snapshot) -> Result<Self> {
            let fragments = snapshot
                .fragments
                .as_ref()
                .map(File::metadata)
                .transpose()
                .context("inspect config/ directory for fragment membership changes")?;
            Ok(Self {
                root: Identity::from_directory(root)?,
                state: Identity::from_directory(state)?,
                // Covers add-then-delete of a fragment even when no surviving file changed.
                fragments: fragments.as_ref().map(FileStamp::of),
                files: snapshot.metadata.iter().map(FileStamp::of).collect(),
            })
        }
    }

    impl PublicationWitness {
        fn open_dirs(&self, state_dir: &Path) -> Result<Option<Directories>> {
            let Some(dirs) = Directories::open(state_dir, &self.file)? else {
                return Ok(None);
            };
            if self.root != Identity::from_directory(&dirs.root)?
                || self.state != Identity::from_directory(&dirs.state)?
                || self.destination != Identity::from_directory(dirs.destination())?
            {
                return Ok(None);
            }
            Ok(Some(dirs))
        }
    }

    struct Directories {
        root: File,
        state: File,
        fragments: Option<File>,
    }

    impl Directories {
        fn open(state_dir: &Path, file: &str) -> Result<Option<Self>> {
            let root_path = state_dir
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let name = state_dir
                .file_name()
                .context("missing configuration directory name")?;
            let Some(root) = available(open(root_path, DIR, Mode::empty()))
                .context("open config proposal workspace")?
            else {
                return Ok(None);
            };
            let Some(state) = available(openat(&root, name, DIR, Mode::empty()))
                .context("open config proposal state directory")?
            else {
                return Ok(None);
            };
            let fragments = if file == MAIN {
                None
            } else {
                let Some(dir) = available(openat(&state, "config", DIR, Mode::empty()))
                    .context("open config/ as a real directory")?
                else {
                    return Ok(None);
                };
                Some(dir)
            };
            Ok(Some(Self {
                root,
                state,
                fragments,
            }))
        }

        fn destination(&self) -> &File {
            self.fragments.as_ref().unwrap_or(&self.state)
        }

        fn sync(&self) -> Result<()> {
            sync_dirs(&self.state, self.destination(), self.fragments.is_some())
        }
    }

    fn available(
        result: std::result::Result<OwnedFd, Errno>,
    ) -> std::result::Result<Option<File>, Errno> {
        match result {
            Ok(fd) => Ok(Some(File::from(fd))),
            Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn sync_dirs(state: &File, destination: &File, is_fragment: bool) -> Result<()> {
        if is_fragment {
            destination.sync_all().context("sync config/ directory")?;
        }
        state.sync_all().context("sync configuration directory")
    }

    pub(in crate::config::set) struct Proposal<'a> {
        id: &'a str,
        file: &'a str,
        base: &'a ProposalBase,
        arm: Box<dyn FnOnce(PublicationWitness) -> Result<()> + 'a>,
        before_exchange: Box<dyn FnOnce() -> Result<()> + 'a>,
    }

    impl Proposal<'_> {
        pub(in crate::config::set) fn check_base(
            &self,
            state_dir: &Path,
            state: &File,
            current: &disk::Snapshot,
        ) -> Result<()> {
            let dirs = Directories::open(state_dir, MAIN)?.ok_or(StaleRevision)?;
            ensure!(
                Identity::from_directory(state)? == Identity::from_directory(&dirs.state)?
                    && *self.base == ProposalBase::from_snapshot(&dirs.root, state, current)?,
                StaleRevision
            );
            ensure!(
                current.files.iter().any(|file| file.name == self.file),
                "a proposal cannot create a configuration file"
            );
            Ok(())
        }

        pub(in crate::config::set) fn publish(
            self,
            state_dir: &Path,
            dir: &File,
            dest: &str,
            temp: &mut Candidate<'_>,
            expected_revision: &str,
        ) -> Result<()> {
            // Stage in state/, so creating or removing our own marker cannot look
            // like fragment membership churn in config/.
            let state = temp.dir;
            let (staged, original) = temp
                .exchange
                .context("missing proposal exchange identities")?;
            let witness = PublicationWitness {
                id: self.id.into(),
                file: self.file.into(),
                root: self.base.root,
                state: Identity::from_directory(state)?,
                destination: Identity::from_directory(dir)?,
                staged,
                original,
            };
            sync_dirs(state, dir, self.file != MAIN)?;
            // The callback may report an error after its journal rename. From here on,
            // even after exchange, only the journal owner may remove the durable marker.
            temp.keep = true;
            (self.arm)(witness)?;
            // Reopen by path to catch replacement of the locked state directory itself.
            let (files, base) = read_proposal_base(state_dir)?;
            ensure!(
                revision(&files) == expected_revision && base == *self.base,
                StaleRevision
            );
            ensure!(
                marker_stat(state, &temp.name)?
                    .as_ref()
                    .and_then(Identity::regular)
                    == Some(staged),
                StaleRevision
            );
            (self.before_exchange)()?;
            exchange(state, &temp.name, dir, dest)?;
            sync_dirs(state, dir, self.file != MAIN)
        }
    }

    #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
    fn exchange(state: &File, marker: &str, dir: &File, dest: &str) -> Result<()> {
        rustix::fs::renameat_with(state, marker, dir, dest, rustix::fs::RenameFlags::EXCHANGE)
            .with_context(|| format!("exchange configuration proposal with {dest}"))
    }

    #[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
    fn exchange(_state: &File, _marker: &str, _dir: &File, _dest: &str) -> Result<()> {
        anyhow::bail!("publishing a configuration proposal requires atomic file exchange")
    }

    pub(in crate::config::set) struct Candidate<'a> {
        dir: &'a File,
        pub(in crate::config::set) name: String,
        keep: bool,
        exchange: Option<(Identity, Identity)>,
    }

    impl<'a> Candidate<'a> {
        pub(in crate::config::set) fn new(
            dir: &'a File,
            text: &str,
            previous: Option<&Metadata>,
            proposal: Option<&Proposal<'_>>,
        ) -> Result<Self> {
            let name = match proposal {
                Some(proposal) => temp_name(proposal.id),
                None => {
                    let token = getrandom::u64().context("name configuration candidate")?;
                    format!(".config-{token:016x}.tmp")
                }
            };
            let flags =
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW;
            let mut file = File::from(
                openat(dir, name.as_str(), flags, Mode::RUSR | Mode::WUSR)
                    .context("create configuration candidate")?,
            );
            let mut temp = Self {
                dir,
                name,
                keep: false,
                exchange: None,
            };
            file.write_all(text.as_bytes())
                .context("write configuration candidate")?;
            if let Some(metadata) = previous {
                file.set_permissions(metadata.permissions())
                    .context("preserve configuration permissions")?;
            }
            file.sync_all().context("sync configuration candidate")?;
            if proposal.is_some() {
                let staged = file
                    .metadata()
                    .context("inspect staged configuration proposal")?;
                let original = previous.context("missing original configuration file")?;
                temp.exchange = Some((Identity::of(&staged), Identity::of(original)));
            }
            Ok(temp)
        }
    }

    impl Drop for Candidate<'_> {
        fn drop(&mut self) {
            if !self.keep {
                let _ = unlinkat(self.dir, self.name.as_str(), AtFlags::empty());
            }
        }
    }
}
