//! Checkout selection and exact fast-forwards under the repository landing lock.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::thread;

use anyhow::{Context, Result, ensure};

use crate::{
    check_target_markers, cmdline, fail, git, git_command, git_raw, git_raw_configured,
    history::is_full_oid, inherit_command_leases, symbolic_branch, work,
};

/// Fast-forward a local base, letting Git protect any checked-out files.
/// Caller holds `landing_lock` across rebase, checks and this update.
pub fn fast_forward(repo: &Path, branch: &str, base: &str) -> Result<()> {
    let args = ["symbolic-ref", "--quiet", "HEAD"];
    let out = git_raw(repo, &args)?;
    let base_ref = format!("refs/heads/{base}");
    match out.status.code() {
        Some(0) if String::from_utf8_lossy(&out.stdout).trim_end() == base_ref => {
            git(repo, &["merge", "--ff-only", "--", branch])?;
        }
        Some(0 | 1) => {
            let refspec = format!("refs/heads/{branch}:{base_ref}");
            git(repo, &["fetch", ".", &refspec])?;
        }
        _ => return Err(fail(repo, &args, &out)),
    }
    Ok(())
}

/// Fast-forward an existing target, merging in its checkout if Git lists one.
/// Caller holds `landing_lock` across rebase, checks and this update.
pub fn fast_forward_in_worktree(repo: &Path, branch: &str, target: &str) -> Result<()> {
    fast_forward_in_worktree_guarded(repo, branch, target, |_| Ok(()))
}

/// Acquire a writer guard for the exact selected checkout, not an earlier branch lookup.
/// When no linked checkout is selected the fallback never discovers one to write into.
pub fn fast_forward_in_worktree_guarded<G>(
    repo: &Path,
    branch: &str,
    target: &str,
    guard: impl FnOnce(&Path) -> Result<G>,
) -> Result<()> {
    let target_ref = format!("refs/heads/{target}");
    if let Some(path) = checked_out_path(repo, &target_ref, false)? {
        let _writer = guard(&path)?;
        ensure_on_branch(&path, &target_ref)?;
        let source = format!("refs/heads/{branch}");
        git(&path, &["merge", "--ff-only", "--", &source])?;
        return Ok(());
    }
    let _writer = guard(repo)?;
    fast_forward(repo, branch, target)
}

/// Require Git object IDs to have the same meaning for ordinary and exact landing commands.
/// Check through Git so this covers loose, packed and alternate ref storage alike.
pub fn require_no_replace_refs(repo: &Path) -> Result<()> {
    ensure!(
        std::env::var_os("GIT_REPLACE_REF_BASE").is_none(),
        "unset GIT_REPLACE_REF_BASE before validating or landing a candidate"
    );
    ensure!(
        git(
            repo,
            &[
                "for-each-ref",
                "--count=1",
                "--format=%(refname)",
                "refs/replace"
            ]
        )?
        .is_empty(),
        "remove Git replacement refs before validating or landing a candidate"
    );
    Ok(())
}

/// Whether the checkout's tracked state matches HEAD with replacement objects disabled.
pub fn has_original_checkout_tree(worktree: &Path) -> Result<bool> {
    // Status can hide these entries, including leftover replacement bytes.
    // `ls-files -v` lowercases assume-unchanged tags and uses S for skip-worktree.
    let args = ["--no-replace-objects", "ls-files", "-v", "-z"];
    let index = git_raw(worktree, &args)?;
    if !index.status.success() {
        return Err(fail(worktree, &args, &index));
    }
    if index.stdout.split(|byte| *byte == 0).any(|entry| {
        entry
            .first()
            .is_some_and(|tag| *tag == b'S' || tag.is_ascii_lowercase())
    }) {
        return Ok(false);
    }
    Ok(git(
        worktree,
        &[
            "--no-replace-objects",
            "--no-optional-locks",
            "-c",
            "core.fsmonitor=false",
            "status",
            "--porcelain",
            "--untracked-files=no",
        ],
    )?
    .is_empty())
}

/// Fast-forward a literal local target from `before` to `candidate`, both full commit IDs.
/// Caller holds the common-directory `landing_lock`. `guard` must authorize the selected
/// checkout (main or linked), or is passed `repo` if the target is not checked out. It is
/// held through the update; a newly discovered checkout is never used as a write target.
///
/// A prepared Git ref transaction checks and locks the old ref before a checked-out tree
/// update. This is not atomic across the ref, index and files: interruption or filesystem
/// failure can leave a partially updated checkout with the old ref. Inspect both before
/// retrying; we do not reset or roll back local files. Editors and Git commands that do
/// not respect Corral's guards are not serialized with the checkout update. This is not
/// a porcelain merge: it doesn't set `ORIG_HEAD` or run merge hooks (reference-transaction
/// hooks still run).
pub fn fast_forward_exact_guarded<G>(
    repo: &Path,
    target: &str,
    before: &str,
    candidate: &str,
    guard: impl FnOnce(&Path) -> Result<G>,
) -> Result<()> {
    let target_ref = format!("refs/heads/{target}");
    ensure!(!target.starts_with('-'), "invalid landing target branch");
    git(repo, &["check-ref-format", &target_ref])?;
    for sha in [before, candidate] {
        ensure!(
            is_full_oid(sha),
            "expected explicit full commit SHA, got {sha:?}"
        );
        let out = git(
            repo,
            &[
                "--no-replace-objects",
                "rev-parse",
                "--verify",
                &format!("{sha}^{{commit}}"),
            ],
        )?;
        ensure!(
            out.trim_end().eq_ignore_ascii_case(sha),
            "expected explicit full commit SHA, got {sha:?}"
        );
    }
    git(
        repo,
        &[
            "--no-replace-objects",
            "merge-base",
            "--is-ancestor",
            before,
            candidate,
        ],
    )
    .context("landing candidate is not a fast-forward from the expected target")?;
    let checkout = checked_out_path(repo, &target_ref, true)?;
    let path = checkout.as_deref().unwrap_or(repo);
    let _writer = guard(path)?;
    let admin = if checkout.is_some() {
        let common = git_path(
            repo,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )?;
        let admin = checkout_admin(path, &common, &target_ref)?;
        check_target_markers(&admin, &common, target)?;
        Some((admin, common))
    } else {
        None
    };

    with_prepared_ref(path, &target_ref, before, candidate, || {
        // --no-deref prevents writing through even a racing symref. Git 2.43 can
        // still compare its old value through the symref, so refuse it under lock.
        ensure!(
            symbolic_branch(path, &target_ref)?.is_none(),
            "landing target is symbolic"
        );
        ensure!(
            checked_out_path(repo, &target_ref, true)? == checkout,
            "landing target checkout changed"
        );
        require_no_replace_refs(path)?;
        if let Some((admin, common)) = &admin {
            ensure!(
                checkout_admin(path, common, &target_ref)? == *admin,
                "landing checkout registration changed"
            );
            if !before.eq_ignore_ascii_case(candidate) {
                protect_ignored_paths(path, before, candidate)?;
                git(
                    path,
                    &[
                        "--no-replace-objects",
                        "read-tree",
                        "-m",
                        "-u",
                        "--no-recurse-submodules",
                        before,
                        candidate,
                    ],
                )
                .context("update landing checkout from the expected tree")?;
            }
        } else {
            // A detached checkout can still own the branch during rebase,
            // bisect or sequencer operations. Ask Git's fetch preflight (which
            // also checks those reservations) without writing a ref or FETCH_HEAD.
            let refspec = format!("{candidate}:{target_ref}");
            let args = [
                "fetch",
                "--dry-run",
                "--no-write-fetch-head",
                "--no-tags",
                "--no-recurse-submodules",
                "--no-auto-maintenance",
                "--refmap=",
                ".",
                &refspec,
            ];
            let out = git_raw_configured(path, &args, |command| {
                command
                    .env("GIT_ALLOW_PROTOCOL", "file")
                    .env("GIT_TERMINAL_PROMPT", "0");
            })?;
            if !out.status.success() {
                return Err(fail(path, &args, &out))
                    .context("verify the target branch is not in use");
            }
        }
        Ok(())
    })
}

fn checked_out_path(
    repo: &Path,
    target_ref: &str,
    require_unique: bool,
) -> Result<Option<PathBuf>> {
    let args = ["worktree", "list", "--porcelain", "-z"];
    let out = git_raw(repo, &args)?;
    if !out.status.success() {
        return Err(fail(repo, &args, &out));
    }
    let branch_field = format!("branch {target_ref}");
    let mut selected = None;
    let mut path = None;
    for field in out.stdout.split(|byte| *byte == 0) {
        if field.is_empty() {
            path = None;
        } else if let Some(name) = field.strip_prefix(b"worktree ") {
            path = Some(name);
        } else if field == branch_field.as_bytes() {
            ensure!(
                selected.is_none(),
                "landing target is checked out more than once"
            );
            selected = Some(path_from_bytes(path.context("malformed worktree path")?)?.to_owned());
            if !require_unique {
                break;
            }
        }
    }
    Ok(selected)
}

fn path_from_bytes(bytes: &[u8]) -> Result<&Path> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        Ok(Path::new(std::ffi::OsStr::from_bytes(bytes)))
    }
    #[cfg(not(unix))]
    Ok(Path::new(
        std::str::from_utf8(bytes).context("decode worktree path")?,
    ))
}

fn git_path(dir: &Path, args: &[&str]) -> Result<PathBuf> {
    let out = git_raw(dir, args)?;
    if !out.status.success() {
        return Err(fail(dir, args, &out));
    }
    Ok(path_from_bytes(
        out.stdout
            .strip_suffix(b"\n")
            .context("unterminated Git path")?,
    )?
    .to_owned())
}

fn ensure_on_branch(path: &Path, target_ref: &str) -> Result<()> {
    ensure!(
        symbolic_branch(path, "HEAD")?.as_deref() == Some(target_ref),
        "{} is no longer on {}",
        path.display(),
        target_ref.strip_prefix("refs/heads/").unwrap_or(target_ref)
    );
    Ok(())
}

fn checkout_admin(path: &Path, common: &Path, target_ref: &str) -> Result<PathBuf> {
    ensure!(
        git_path(path, &["rev-parse", "--show-toplevel"])? == path,
        "{} is no longer its registered checkout root",
        path.display()
    );
    ensure!(
        git_path(
            path,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"]
        )? == common,
        "landing checkout belongs to another repository"
    );
    let admin = git_path(path, &["rev-parse", "--absolute-git-dir"])?;
    if admin != common {
        ensure!(
            admin.parent() == Some(common.join("worktrees").as_path()),
            "unexpected landing checkout registration"
        );
        let backlink = std::fs::read(admin.join("gitdir"))
            .context("read landing checkout registration backlink")?;
        let backlink = path_from_bytes(backlink.strip_suffix(b"\n").unwrap_or(&backlink))?;
        let git_file = path.join(".git");
        ensure!(
            git_file
                .symlink_metadata()
                .context("inspect landing checkout .git")?
                .is_file()
                && admin
                    .join(backlink)
                    .canonicalize()
                    .context("resolve landing checkout registration backlink")?
                    == git_file
                        .canonicalize()
                        .context("resolve landing checkout .git")?,
            "landing registration points to another checkout"
        );
    }
    ensure_on_branch(path, target_ref)?;
    Ok(admin)
}

fn protect_ignored_paths(path: &Path, before: &str, candidate: &str) -> Result<()> {
    // read-tree's ordinary two-tree safety check can still overwrite ignored
    // files. Refuse colliding paths (including file/directory replacements).
    // Collapse ignored directories so this doesn't enumerate their build output.
    let ignored_args = [
        "ls-files",
        "--others",
        "--ignored",
        "--exclude-standard",
        "--directory",
        "--no-empty-directory",
        "-z",
    ];
    let ignored = git_raw(path, &ignored_args)?;
    if !ignored.status.success() {
        return Err(fail(path, &ignored_args, &ignored));
    }
    if ignored.stdout.is_empty() {
        return Ok(());
    }
    let changed_args = [
        "--no-replace-objects",
        "diff-tree",
        "-r",
        "--no-commit-id",
        "--no-renames",
        "--diff-filter=AMT",
        "--name-only",
        "-z",
        before,
        candidate,
        "--",
    ];
    let changed = git_raw(path, &changed_args)?;
    if !changed.status.success() {
        return Err(fail(path, &changed_args, &changed));
    }
    let ignore_case = git(
        path,
        &[
            "config",
            "--type=bool",
            "--default=false",
            "--get",
            "core.ignorecase",
        ],
    )?
    .trim_end()
        == "true";
    let key = |path: &[u8]| {
        let path = path.strip_suffix(b"/").unwrap_or(path);
        if ignore_case {
            String::from_utf8_lossy(path).to_lowercase().into_bytes()
        } else {
            path.to_vec()
        }
    };
    let ignored: BTreeSet<Vec<u8>> = ignored
        .stdout
        .split(|b| *b == 0)
        .filter(|path| !path.is_empty())
        .map(key)
        .collect();
    for name in changed
        .stdout
        .split(|b| *b == 0)
        .filter(|path| !path.is_empty())
    {
        let name = key(name);
        // A collapsed ignored directory containing the new name is treated
        // conservatively as occupied even if only a sibling file exists.
        let ancestor = name
            .iter()
            .enumerate()
            .any(|(i, b)| *b == b'/' && ignored.contains(&name[..i]));
        let same = ignored.contains(name.as_slice());
        let mut directory = name.clone();
        directory.push(b'/');
        let descendant = ignored
            .range(directory.clone()..)
            .next()
            .is_some_and(|entry| entry.starts_with(&directory));
        ensure!(
            !(ancestor || same || descendant),
            "landing checkout has ignored files in the way of {}",
            String::from_utf8_lossy(&name)
        );
    }
    Ok(())
}

fn with_prepared_ref(
    dir: &Path,
    target_ref: &str,
    before: &str,
    candidate: &str,
    update_checkout: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let args = [
        "--no-replace-objects",
        "update-ref",
        "-m",
        "corral: fast-forward landing target",
        "--stdin",
    ];
    let command_line = cmdline(dir, &args);
    work::record();
    let _timer = work::timed();
    let mut command = git_command(dir, &args);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let leases = inherit_command_leases(&mut command)?;
    let mut child = command
        .spawn()
        .with_context(|| format!("spawn `{command_line}`"))?;
    drop(leases);
    let mut stdin = child.stdin.take().context("missing update-ref stdin")?;
    let mut stdout = BufReader::new(child.stdout.take().context("missing update-ref stdout")?);
    let mut stderr = child.stderr.take().context("missing update-ref stderr")?;

    thread::scope(move |scope| {
        // Git sends hook stdout to its stderr. Drain it concurrently so even
        // a verbose prepared hook cannot block the protocol acknowledgement.
        let drain = thread::Builder::new().spawn_scoped(scope, move || {
            let mut bytes = Vec::new();
            stderr.read_to_end(&mut bytes)?;
            Ok::<_, std::io::Error>(bytes)
        });
        let transaction = (|| -> Result<()> {
            ensure!(drain.is_ok(), "cannot start update-ref stderr reader");
            write!(
                stdin,
                "start\noption no-deref\nupdate {target_ref} {candidate} {before}\nprepare\n"
            )
            .context("request expected-old ref transaction")?;
            let mut reply = String::new();
            for expected in ["start: ok\n", "prepare: ok\n"] {
                reply.clear();
                stdout
                    .read_line(&mut reply)
                    .context("read update-ref preparation response")?;
                ensure!(
                    reply == expected,
                    "unexpected update-ref preparation response: {reply:?}"
                );
            }
            if let Err(error) = update_checkout() {
                // Preserve the checkout error instead of reporting Git's EOF in
                // an open transaction. EOF still aborts if the parent is lost.
                let _ = stdin.write_all(b"abort\n");
                return Err(error);
            }
            stdin
                .write_all(b"commit\n")
                .context("commit prepared landing ref")
        })();
        // EOF aborts a started transaction unless Git received `commit`. Also
        // aborts if the parent dies before sending that command.
        drop(stdin);
        let status = child
            .wait()
            .with_context(|| format!("wait for `{command_line}`"));
        let stderr = drain
            .context("start update-ref stderr reader")?
            .join()
            .map_err(|_| anyhow::anyhow!("update-ref stderr reader panicked"))?
            .context("read update-ref stderr")?;
        let status = status?;
        ensure!(
            status.success(),
            "`{command_line}` failed ({status}): {}",
            String::from_utf8_lossy(&stderr).trim()
        );
        transaction
    })
}
