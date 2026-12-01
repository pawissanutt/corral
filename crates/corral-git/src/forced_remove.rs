//! Finishes a forced worktree removal that Git abandoned part-way.

use std::path::Path;

use anyhow::{Context, Result};

/// Git drops a worktree's registration even when it cannot delete every file, for example
/// below a directory a build cache left read-only. The remaining tree is then no worktree
/// at all, so no later `worktree remove` can retire it.
///
/// True only for that case: Git reported a failed deletion and no longer lists the path.
/// A directory Git never managed fails differently and is left alone.
pub(crate) fn abandoned(repo: &Path, path: &Path, error: &anyhow::Error) -> bool {
    if !format!("{error:#}").contains("failed to delete") || !path.is_dir() {
        return false;
    }
    let Ok(list) = crate::git(repo, &["worktree", "list", "--porcelain"]) else {
        return false;
    };
    let resolved = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let target = resolved(path);
    !list
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .any(|listed| resolved(Path::new(listed)) == target)
}

/// Restores owner access below `path` and deletes it.
pub(crate) fn finish(path: &Path) -> Result<()> {
    restore_owner_access(path);
    std::fs::remove_dir_all(path)
        .with_context(|| format!("removing unregistered worktree {}", path.display()))
}

#[cfg(unix)]
fn restore_owner_access(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;

    // Failures surface through the deletion that follows.
    let Ok(metadata) = std::fs::symlink_metadata(dir) else {
        return;
    };
    if !metadata.is_dir() {
        return;
    }
    let mode = metadata.permissions().mode();
    if mode & 0o700 != 0o700 {
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode | 0o700));
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            restore_owner_access(&entry.path());
        }
    }
}

#[cfg(not(unix))]
fn restore_owner_access(_dir: &Path) {}
