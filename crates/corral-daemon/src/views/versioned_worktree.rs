//! Authorize versioned live reads against the current session and retain the confined checkout.
use std::{
    fs::File,
    io::{self, Read},
    os::fd::{AsFd, OwnedFd},
    path::{Path, PathBuf},
};

use corral_engine::{Engine, Run};
use corral_protocol::detail::{FileUnavailable, SessionFileSearch, SessionFiles};
use rustix::{
    fs::{AtFlags, FileType, Stat, StatxFlags, fstat, statx},
    io::Errno,
};
use sha2::{Digest, Sha256};

use super::{NotFound, session_files::linux as live, versioned_files::valid_path};
use crate::{sessions, state::Shared};
use FileUnavailable::{
    AccessRefused, MissingPath, MissingVersion, ReadFailed, TooLarge, UnsupportedPreview,
};

type Result<T> = std::result::Result<T, FileUnavailable>;

pub(super) struct Worktree<'a> {
    pub(super) identity: String,
    pub(super) session: String,
    shared: &'a Shared,
    engine: &'a Engine,
    project: String,
    repo: PathBuf,
    checkout: PathBuf,
    root: OwnedFd,
    stamp: RootStamp,
}

pub(super) fn open<'a>(
    shared: &'a Shared,
    engine: &'a Engine,
    project: &str,
    repo: &Path,
    session: &str,
) -> Result<Worktree<'a>> {
    let session = canonical_session(session)?;
    let (checkout, run) = authorize(shared, engine, project, repo, &session)?;
    let root = checkout_fd(repo, &checkout)?;
    let stamp = registered_stamp(engine, &run, &root)?;
    let worktree = Worktree {
        identity: stamp.identity(project, &session),
        session,
        shared,
        engine,
        project: project.to_owned(),
        repo: repo.to_owned(),
        checkout,
        root,
        stamp,
    };
    worktree.confirm()?;
    Ok(worktree)
}

impl Worktree<'_> {
    pub(super) fn list(&self, path: &str) -> Result<SessionFiles> {
        if !valid_path(path, true) {
            return Err(AccessRefused);
        }
        self.read(|root| {
            let relative = Path::new(if path.is_empty() { "." } else { path });
            let fd = live::open_directory(root, relative).map_err(path_error)?;
            let stamp = RootStamp::capture(&fd)?;
            // An opened directory may be renamed during enumeration. Only admit names
            // still reachable by confined lookup from the checkout, before capping results.
            let prefix = if path.is_empty() {
                String::new()
            } else {
                format!("{path}/")
            };
            let listing = live::list_directory(fd, path, "", |entry| {
                let child = format!("{prefix}{}", entry.name);
                if !valid_path(&child, false) {
                    return false;
                }
                live::pin_entry(root, &child)
                    .and_then(fstat)
                    .is_ok_and(|st| match FileType::from_raw_mode(st.st_mode) {
                        FileType::Directory => entry.directory,
                        FileType::RegularFile => !entry.directory && st.st_nlink == 1,
                        _ => false,
                    })
            })
            .map_err(|error| layer_error(error, MissingPath))?;
            let current = live::open_directory(root, relative).map_err(path_error)?;
            if RootStamp::capture(&current)? != stamp {
                return Err(ReadFailed);
            }
            Ok(listing)
        })
    }

    pub(super) fn search(&self, query: &str, limit: usize) -> Result<SessionFileSearch> {
        self.read(|root| {
            live::search_files(root, query, limit, &|path| valid_path(path, false))
                .map_err(|_| ReadFailed)
        })
    }

    pub(super) fn bytes(&self, path: &str, max: usize) -> Result<Vec<u8>> {
        if !valid_path(path, false) {
            return Err(AccessRefused);
        }
        self.read(|root| read_bytes(root, path, max))
    }

    fn read<T>(&self, read: impl FnOnce(&OwnedFd) -> Result<T>) -> Result<T> {
        self.confirm()?;
        let result = read(&self.root);
        // A task can be ended and its checkout reused (with the same inode), or somebody
        // can rename a checkout while the confined read holds its old descriptor. Neither
        // authorizes replying with data from the old scope.
        self.confirm()?;
        result
    }

    fn confirm(&self) -> Result<()> {
        let (checkout, run) = authorize(
            self.shared,
            self.engine,
            &self.project,
            &self.repo,
            &self.session,
        )?;
        if checkout != self.checkout
            || registered_stamp(self.engine, &run, &checkout_fd(&self.repo, &checkout)?)?
                != self.stamp
        {
            return Err(MissingVersion);
        }
        Ok(())
    }
}

fn canonical_session(session: &str) -> Result<String> {
    let (task, run) = sessions::run_target(session).map_err(|_| AccessRefused)?;
    // The legacy `/reviewer` alias moves when another review starts; pins never do.
    let run = run.ok_or(AccessRefused)?;
    Ok(format!("{task}/{run}"))
}

fn authorize(
    shared: &Shared,
    engine: &Engine,
    project: &str,
    repo: &Path,
    session: &str,
) -> Result<(PathBuf, Run)> {
    let (task_id, run_id) = session.split_once('/').ok_or(AccessRefused)?;
    let task = engine
        .store
        .get_task(task_id)
        .map_err(|_| ReadFailed)?
        .ok_or(MissingVersion)?;
    if task.project.as_deref() != Some(project) {
        return Err(AccessRefused);
    }
    let run = engine
        .store
        .get_run(task_id, run_id)
        .map_err(|_| ReadFailed)?
        .ok_or(MissingVersion)?;
    if run.ended.is_some() || run.task != task_id || run.id != run_id {
        return Err(MissingVersion);
    }
    let checkout = live::task_worktree(shared, engine, &run, &task)
        .map_err(|error| layer_error(error, MissingVersion))?;
    if checkout.parent().and_then(Path::parent) != Some(repo) {
        return Err(AccessRefused);
    }
    Ok((checkout, run))
}

fn registered_stamp(engine: &Engine, run: &Run, root: &OwnedFd) -> Result<RootStamp> {
    let directory = File::from(root.try_clone().map_err(|_| ReadFailed)?);
    let git_pointer = File::from(live::pin_entry(root, ".git").map_err(root_error)?);
    let registered = engine
        .matches_registered_checkout(
            run,
            &directory.metadata().map_err(|_| ReadFailed)?,
            &git_pointer.metadata().map_err(|_| ReadFailed)?,
        )
        .map_err(|_| ReadFailed)?;
    if !registered {
        return Err(MissingVersion);
    }
    RootStamp::capture(root)
}

fn checkout_fd(repo: &Path, checkout: &Path) -> Result<OwnedFd> {
    let local = checkout.strip_prefix(repo).map_err(|_| AccessRefused)?;
    let repo = live::open_absolute(repo).map_err(root_error)?;
    live::open_directory(&repo, local).map_err(root_error)
}

#[derive(PartialEq, Eq)]
struct RootStamp {
    dev: (u32, u32),
    ino: u64,
    born: (i64, u32),
}

impl RootStamp {
    fn capture(fd: &OwnedFd) -> Result<Self> {
        let fields = StatxFlags::INO | StatxFlags::BTIME;
        let st = statx(fd, "", AtFlags::EMPTY_PATH, fields).map_err(root_error)?;
        // Inodes may be reused and ctime changes when ordinary edits add or remove names.
        // Without birth time there is no stable lifetime identity; fail closed.
        if st.stx_mask & fields.bits() != fields.bits() {
            return Err(AccessRefused);
        }
        Ok(Self {
            dev: (st.stx_dev_major, st.stx_dev_minor),
            ino: st.stx_ino,
            born: (st.stx_btime.tv_sec, st.stx_btime.tv_nsec),
        })
    }

    fn identity(&self, project: &str, session: &str) -> String {
        let mut hash = Sha256::new();
        hash.update(b"corral/live-worktree/v1\0");
        hash.update(project.as_bytes());
        hash.update([0]);
        hash.update(session.as_bytes());
        hash.update([0]);
        hash.update(self.dev.0.to_le_bytes());
        hash.update(self.dev.1.to_le_bytes());
        hash.update(self.ino.to_le_bytes());
        hash.update(self.born.0.to_le_bytes());
        hash.update(self.born.1.to_le_bytes());
        format!("{:x}", hash.finalize())
    }
}

fn regular_stat(fd: impl AsFd) -> Result<Stat> {
    let stat = fstat(fd).map_err(path_error)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err(UnsupportedPreview);
    }
    if stat.st_nlink != 1 {
        return Err(AccessRefused);
    }
    Ok(stat)
}

fn open_regular(root: &OwnedFd, path: &str) -> Result<(File, Stat)> {
    let pinned = live::pin_entry(root, path).map_err(path_error)?;
    // Inspect through O_PATH before opening for I/O. Never open directories, devices,
    // pipes or sockets for reading, even when they are replaced during lookup.
    regular_stat(&pinned)?;
    let file = live::open_pinned(&pinned).map_err(|error| io_error(&error, path_error))?;
    let stat = regular_stat(&file)?;
    Ok((file, stat))
}

fn read_bytes(root: &OwnedFd, path: &str, max: usize) -> Result<Vec<u8>> {
    let (file, before) = open_regular(root, path)?;
    let size = usize::try_from(before.st_size).map_err(|_| TooLarge)?;
    if size > max {
        return Err(TooLarge);
    }
    let mut bytes = Vec::with_capacity(size);
    (&file)
        .take((max as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| io_error(&error, path_error))?;
    if bytes.len() > max {
        return Err(TooLarge);
    }
    let after = regular_stat(&file)?;
    let current = regular_stat(live::pin_entry(root, path).map_err(path_error)?)?;
    if !same_file(&before, &after) || !same_file(&after, &current) {
        return Err(ReadFailed);
    }
    Ok(bytes)
}

fn same_file(a: &Stat, b: &Stat) -> bool {
    (
        a.st_dev,
        a.st_ino,
        a.st_size,
        a.st_ctime,
        a.st_ctime_nsec,
        a.st_mtime,
        a.st_mtime_nsec,
    ) == (
        b.st_dev,
        b.st_ino,
        b.st_size,
        b.st_ctime,
        b.st_ctime_nsec,
        b.st_mtime,
        b.st_mtime_nsec,
    )
}

fn root_error(error: Errno) -> FileUnavailable {
    match path_error(error) {
        MissingPath => MissingVersion,
        reason => reason,
    }
}

fn path_error(error: Errno) -> FileUnavailable {
    match error {
        Errno::NOENT | Errno::NOTDIR => MissingPath,
        Errno::ACCESS
        | Errno::PERM
        | Errno::LOOP
        | Errno::XDEV
        | Errno::INVAL
        | Errno::AGAIN
        | Errno::NAMETOOLONG => AccessRefused,
        _ => ReadFailed,
    }
}

fn io_error(error: &io::Error, classify: impl FnOnce(Errno) -> FileUnavailable) -> FileUnavailable {
    error
        .raw_os_error()
        .map_or(ReadFailed, |code| classify(Errno::from_raw_os_error(code)))
}

fn layer_error(error: anyhow::Error, missing: FileUnavailable) -> FileUnavailable {
    if let Some(&errno) = error.downcast_ref::<Errno>() {
        return match path_error(errno) {
            MissingPath => missing,
            reason => reason,
        };
    }
    if let Some(err) = error.downcast_ref::<io::Error>() {
        return io_error(err, |errno| match path_error(errno) {
            MissingPath => missing,
            reason => reason,
        });
    }
    if error.is::<NotFound>() {
        missing
    } else {
        ReadFailed
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{Fixture, git};
    use super::*;
    use corral_engine::{Op, runner::SessionStatus};
    use std::fs;

    #[test]
    fn failed_fresh_retry_does_not_reauthorize_the_reset_checkout_in_the_old_run() {
        let fixture = Fixture::new();
        fixture.project();
        let shared = &fixture.shared;
        let repo = shared.root().join("repo").canonicalize().unwrap();
        fs::write(repo.join("note"), "base\n").unwrap();
        git(&repo, &["add", "note"]);
        git(&repo, &["commit", "-qm", "Add note"]);
        let id = fixture.named_task("Read before retry", Some("demo"));
        let run = fixture.dispatch(&id);
        let engine = shared.engine().unwrap();
        let session = format!("{}/{}", run.task, run.id);
        let resolve = || open(shared, &engine, "demo", &repo, &session);
        let original = resolve().unwrap();
        fs::write(run.worktree.join("note"), "dirty\n").unwrap();
        assert_eq!(original.bytes("note", 16).unwrap(), b"dirty\n");

        fixture
            .runner
            .set_start_hook(|_| anyhow::bail!("replacement failed to start"));
        let retry = Op::Retry {
            id: id.clone(),
            profile: None,
            fresh: true,
            note: None,
        };
        let err = engine.apply(retry.clone(), false).unwrap_err();
        assert!(format!("{err:#}").contains("replacement failed to start"));
        assert_eq!(fs::read(run.worktree.join("note")).unwrap(), b"base\n");
        assert!(
            engine
                .store
                .get_run(&id, &run.id)
                .unwrap()
                .unwrap()
                .ended
                .is_none()
        );
        assert_eq!(original.bytes("note", 16), Err(MissingVersion));
        assert!(matches!(resolve(), Err(MissingVersion)));

        fixture.runner.clear_start_hook();
        let next = engine.apply(retry, false).unwrap().run.unwrap();
        let session = format!("{}/{}", next.task, next.id);
        let replacement = open(shared, &engine, "demo", &repo, &session).unwrap();
        assert_eq!(replacement.bytes("note", 16).unwrap(), b"base\n");
        assert_ne!(replacement.identity, original.identity);
    }

    #[test]
    fn failed_send_back_revokes_the_old_pin_even_when_no_process_needs_stopping() {
        let fixture = Fixture::new();
        fixture.project();
        let shared = &fixture.shared;
        let repo = shared.root().join("repo").canonicalize().unwrap();
        let id = fixture.named_task("Read before send-back", Some("demo"));
        let run = fixture.dispatch(&id);
        let engine = shared.engine().unwrap();
        fs::write(run.worktree.join("note"), "submitted\n").unwrap();
        engine
            .apply(
                Op::Done {
                    id: id.clone(),
                    summary: "submission".into(),
                },
                false,
            )
            .unwrap();
        let session = format!("{}/{}", run.task, run.id);
        let original = open(shared, &engine, "demo", &repo, &session).unwrap();
        fixture
            .runner
            .set_status(run.session.as_ref().unwrap(), SessionStatus::Gone);
        fixture.runner.set_start_hook(|spec| {
            fs::write(spec.cwd.join("note"), "successor\n")?;
            anyhow::bail!("replacement failed to start")
        });
        let err = engine
            .apply(
                Op::Changes {
                    id,
                    text: "revise".into(),
                },
                false,
            )
            .unwrap_err();
        assert!(format!("{err:#}").contains("replacement failed to start"));
        assert!(fixture.runner.stops().is_empty());
        assert_eq!(fs::read(run.worktree.join("note")).unwrap(), b"successor\n");
        assert_eq!(original.bytes("note", 16), Err(MissingVersion));
    }

    #[test]
    fn checkout_identity_survives_edits_but_not_same_path_replacement() {
        let fixture = Fixture::new();
        fixture.project();
        let id = fixture.named_task("Read files", Some("demo"));
        let run = fixture.dispatch(&id);
        let shared = &fixture.shared;
        let repo = shared.root().join("repo").canonicalize().unwrap();
        let engine = shared.engine().unwrap();
        let checkout = &run.worktree;
        let session = format!("{}/{}", run.task, run.id);
        let reopen = || open(shared, &engine, "demo", &repo, &session);
        let first = reopen().unwrap();
        fs::write(checkout.join("note"), "dirty").unwrap();
        assert_eq!(reopen().unwrap().identity, first.identity);
        assert_eq!(first.bytes("note", 16).unwrap(), b"dirty");

        let old = checkout.with_file_name("old");
        fs::rename(checkout, &old).unwrap();
        fs::create_dir(checkout).unwrap();
        fs::copy(old.join(".git"), checkout.join(".git")).unwrap();
        fs::write(checkout.join("note"), "new").unwrap();
        assert!(matches!(reopen(), Err(MissingVersion)));
        assert_eq!(first.bytes("note", 16), Err(MissingVersion));
    }
}
