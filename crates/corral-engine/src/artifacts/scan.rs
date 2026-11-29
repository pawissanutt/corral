use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

use crate::{Engine, error::refuse};

impl Engine {
    /// Select artifact candidates from the submitted change and ignored evidence scratch.
    pub(crate) fn scan_artifacts(
        &self,
        worktree: &Path,
        base: &str,
        head: &str,
    ) -> Result<Vec<PathBuf>> {
        let globs = &self.config.artifacts.globs;
        if globs.is_empty() {
            return Ok(Vec::new());
        }
        let changed = corral_git::changed_path_bytes_between(worktree, base, head)
            .context("list submitted paths for artifact collection")?;
        let scratch = corral_git::ignored_artifact_scratch(worktree)
            .context("list ignored evidence for artifact collection")?;
        // Text globs cannot match non-UTF-8 names; those paths must not block submission.
        let changed = changed
            .into_iter()
            .filter_map(|path| String::from_utf8(path).ok());
        scan_globs(worktree, globs, changed.chain(scratch))
    }
}

/// Filter repository-relative Git paths by the configured globs without walking the worktree.
pub(super) fn scan_globs(
    worktree: &Path,
    globs: &[String],
    candidates: impl IntoIterator<Item = String>,
) -> Result<Vec<PathBuf>> {
    use std::path::Component;

    let mut patterns = Vec::new();
    for pattern in globs {
        let path = Path::new(pattern);
        if path.components().any(|part| {
            matches!(
                part,
                Component::RootDir | Component::Prefix(_) | Component::ParentDir
            )
        }) {
            return Err(refuse(
                format!(
                    "artifact glob must stay inside the worktree: {pattern}; correct .corral-next/corral.toml"
                ),
                vec![],
            ));
        }
        // A trailing separator requires a directory, which cannot be an artifact.
        if !pattern.ends_with(std::path::is_separator) {
            let normalized = path
                .components()
                .filter_map(|part| match part {
                    Component::Normal(value) => value.to_str(),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("/");
            patterns.push(glob::Pattern::new(&normalized).context("parse artifact glob")?);
        }
    }
    let options = glob::MatchOptions {
        require_literal_separator: true,
        ..glob::MatchOptions::new()
    };
    let root = worktree
        .canonicalize()
        .context("resolve artifact scan worktree")?;
    let mut found = BTreeSet::new();
    for candidate in candidates {
        if !patterns.iter().any(|p| p.matches_with(&candidate, options)) {
            continue;
        }
        let path = root.join(candidate);
        if path.is_file()
            && path
                .canonicalize()
                .context("resolve matched artifact path")?
                .starts_with(&root)
        {
            found.insert(path);
        }
    }
    Ok(found.into_iter().collect())
}
