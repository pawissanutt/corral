use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::{
    Config, Role,
    config::{Job, ResolvedProfile},
};

pub(crate) fn resolve(
    config: &Config,
    name: &str,
    role: Role,
    pi: bool,
) -> Result<Option<ResolvedProfile>> {
    if !pi {
        return Ok(config.resolve_profile(name).ok());
    }
    let job = match role {
        Role::Worker => Job::Worker,
        Role::Reviewer => Job::Reviewer,
    };
    config.check_job(name, job)?;
    Ok(Some(config.resolve_profile(name)?))
}

pub(crate) fn write(dir: &Path, profile: &ResolvedProfile) -> Result<PathBuf> {
    let dir = dir.canonicalize().context("resolve Pi profile directory")?;
    let path = dir.join("profile.json");
    let mut file =
        tempfile::NamedTempFile::new_in(&dir).context("create private Pi profile file")?;
    #[cfg(unix)]
    {
        use std::{fs::Permissions, os::unix::fs::PermissionsExt};
        file.as_file()
            .set_permissions(Permissions::from_mode(0o600))
            .context("set Pi profile file permissions")?;
    }
    serde_json::to_writer(file.as_file_mut(), profile).context("write resolved Pi profile")?;
    file.persist(&path).context("install resolved Pi profile")?;
    Ok(path)
}
