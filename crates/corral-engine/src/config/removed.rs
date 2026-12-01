use std::path::Path;

use corral_types::ConfigProblem;

use super::problem;

pub(super) const PI_FILE: &str = "pi.toml";

pub(super) fn problems(table: &toml::Table, state_dir: &Path) -> Vec<ConfigProblem> {
    let removed = |key: String| {
        let message = format!("{key} was removed; run corral-next config migrate-profiles");
        problem(key, message)
    };
    let mut problems = Vec::new();
    if let Some(profiles) = table.get("profiles").and_then(toml::Value::as_table) {
        for (name, profile) in profiles {
            if profile
                .as_table()
                .is_some_and(|p| p.contains_key("acp_mode"))
            {
                problems.push(removed(format!("profiles.{name}.acp_mode")));
            }
        }
    }
    if state_dir.join(PI_FILE).symlink_metadata().is_ok() {
        let mut problem = removed(PI_FILE.into());
        problem.file = Some(PI_FILE.into());
        problems.push(problem);
    }
    problems
}

#[cfg(unix)]
pub(super) use archive::Archive;

#[cfg(unix)]
mod archive {
    use std::{
        fs::{File, Metadata},
        os::unix::fs::MetadataExt,
    };

    use anyhow::{Context, Result, bail, ensure};
    use rustix::{
        fs::{AtFlags, statat},
        io::Errno,
    };

    use super::PI_FILE;
    use crate::pi_preferences::read_file;

    const ARCHIVED: &str = "pi.toml.migrated";

    pub(in crate::config) struct Archive<'a> {
        expected: &'a str,
        metadata: Metadata,
    }

    impl<'a> Archive<'a> {
        pub(in crate::config) fn prepare(state: &File, expected: &'a str) -> Result<Self> {
            check_destination(state)?;
            let (text, metadata) = read_file(state)?;
            let metadata = metadata.context("pi.toml disappeared before migration")?;
            ensure!(text == expected, "pi.toml changed; rerun the migration");
            Ok(Self { expected, metadata })
        }

        pub(in crate::config) fn recheck(&self, state: &File) -> Result<()> {
            let (text, metadata) = read_file(state)?;
            let identity = |meta: &Metadata| (meta.dev(), meta.ino(), meta.mode());
            ensure!(
                text == self.expected
                    && metadata.is_some_and(|m| identity(&m) == identity(&self.metadata)),
                "pi.toml changed; rerun the migration"
            );
            check_destination(state)
        }

        pub(in crate::config) fn finish(self, state: &File) -> Result<()> {
            let result = || -> Result<()> {
                self.recheck(state)?;
                #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
                rustix::fs::renameat_with(
                    state,
                    PI_FILE,
                    state,
                    ARCHIVED,
                    rustix::fs::RenameFlags::NOREPLACE,
                )?;
                #[cfg(not(any(
                    target_os = "linux",
                    target_os = "android",
                    target_vendor = "apple"
                )))]
                rustix::fs::renameat(state, PI_FILE, state, ARCHIVED)?;
                Ok(())
            };
            result().context("configuration files were written, but pi.toml could not be renamed to pi.toml.migrated")
        }
    }

    fn check_destination(state: &File) -> Result<()> {
        match statat(state, ARCHIVED, AtFlags::SYMLINK_NOFOLLOW) {
            Ok(_) => bail!("{ARCHIVED} already exists; move it before migrating"),
            Err(Errno::NOENT) => Ok(()),
            Err(error) => Err(error).with_context(|| format!("inspect {ARCHIVED}")),
        }
    }
}
