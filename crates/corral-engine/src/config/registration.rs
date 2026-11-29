//! Read-only validation for registering a project checkout and its base branch.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};

/// Resolve a project path against the workspace and require a checkout root.
pub fn checkout(root: &Path, path: &Path) -> Result<PathBuf> {
    ensure!(
        !path.as_os_str().is_empty(),
        "project path must not be empty"
    );
    let resolved = root.join(path);
    let canonical = resolved.canonicalize().with_context(|| {
        format!(
            "project path {} does not exist or cannot be accessed",
            resolved.display()
        )
    })?;
    ensure!(
        canonical.is_dir(),
        "project path {} is not a directory",
        resolved.display()
    );
    ensure!(
        corral_git::is_repo(&canonical),
        "project path {} is not a Git checkout (bare repositories are not supported)",
        resolved.display()
    );
    let top = corral_git::repo_root(&canonical)
        .with_context(|| format!("finding Git checkout root for {}", resolved.display()))?
        .canonicalize()
        .with_context(|| format!("resolving Git checkout root for {}", resolved.display()))?;
    ensure!(
        canonical == top,
        "project path {} is inside a Git checkout; use its root {} instead",
        resolved.display(),
        top.display()
    );
    Ok(top)
}

/// Verify the configured base, or Git's default branch, is a local branch with a commit.
pub fn local_base(repo: &Path, configured: Option<&str>) -> Result<String> {
    let base = match configured {
        Some(base) => base.to_owned(),
        None => corral_git::default_branch(repo)
            .context("determining the default branch; specify a local branch with --base")?
            .context("no default branch found; specify a local branch with --base")?,
    };
    let guidance =
        || format!("base {base:?} must name a local branch with a commit; specify one with --base");
    ensure!(
        corral_git::local_branch_has_commit(repo, &base).with_context(&guidance)?,
        "{}",
        guidance()
    );
    Ok(base)
}
