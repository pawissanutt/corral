//! Validate the candidate with the engine before atomically replacing corral.toml.
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use corral_engine::{Config, Refusal, Store, refuse};
use corral_protocol::config::ConfigDocument;
use corral_types::ConfigProblem;
use sha2::{Digest, Sha256};

use crate::state::Shared;

pub(crate) mod acp_probe;
pub(crate) mod pi_hosted_tool_models;
pub(crate) mod pi_hosted_tools;
pub(crate) mod pi_skills;
pub(crate) mod pi_startup;
pub(crate) mod project;

fn path(root: &Path) -> PathBuf {
    root.join(crate::STATE_DIR).join("corral.toml")
}

pub(crate) fn fingerprint(root: &Path) -> Result<Option<[u8; 32]>> {
    let path = path(root);
    match fs::read(&path) {
        Ok(bytes) => Ok(Some(Sha256::digest(bytes).into())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("read {}", path.display())),
    }
}

fn revision(toml: &str) -> String {
    format!("{:x}", Sha256::digest(toml.as_bytes()))
}

pub(crate) fn get(shared: &Shared) -> Result<ConfigDocument> {
    get_at(shared.root())
}

pub(crate) fn get_at(root: &Path) -> Result<ConfigDocument> {
    let path = path(root);
    let toml = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    Ok(ConfigDocument {
        revision: Some(revision(&toml)),
        toml,
    })
}

pub(crate) fn put(shared: &Shared, document: ConfigDocument) -> Result<ConfigDocument> {
    save(shared, document, None)
}

fn save(
    shared: &Shared,
    mut document: ConfigDocument,
    new_project: Option<&str>,
) -> Result<ConfigDocument> {
    let candidate = Config::check(shared.root(), &document.toml).map_err(config_problems)?;
    let expected = document.revision.as_deref().ok_or_else(|| {
        refuse(
            "Missing saved configuration revision. Reload it before saving.",
            vec![],
        )
    })?;
    let state = shared.root().join(crate::STATE_DIR);
    let fence = crate::automation::fence(&state)?;
    let path = path(shared.root());
    let mut file =
        tempfile::NamedTempFile::new_in(&state).context("create candidate configuration")?;
    file.write_all(document.toml.as_bytes())
        .context("write candidate configuration")?;
    let permissions = fs::metadata(&path)
        .context("read current configuration permissions")?
        .permissions();
    file.as_file()
        .set_permissions(permissions)
        .context("set candidate configuration permissions")?;
    file.as_file().sync_all()?;
    let digest = Sha256::digest(document.toml.as_bytes()).into();
    let store = Store::open(&state.join("corral.db"))?;
    // Registration updates read models without waking task sync.
    shared.update_config_fingerprint(new_project.is_none(), || {
        let current = fingerprint(shared.root())?.context("missing corral.toml")?;
        if expected != format!("{:x}", sha2::digest::Output::<Sha256>::from(current)) {
            return Err(StaleRevision.into());
        }
        // An immediate transaction excludes event writers through config publication.
        store.transaction(|store| {
            // Reusing an orphaned key could let periodic sync pick up old work even without a nudge.
            if let Some(key) = new_project
                && store.open_project_counts()?.contains_key(key)
            {
                return Err(refuse(
                    format!("project key {key:?} belongs to open tasks; choose a new key or ask the owner to resolve those tasks before restoring the key"),
                    vec![],
                ));
            }
            crate::automation::stage(
                &fence,
                current,
                digest,
                &candidate,
                store.latest_seq()?,
                jiff::Timestamp::now(),
            )?;
            file.persist(&path).context("replace corral.toml")?;
            fs::File::open(&state)?.sync_all()?;
            Ok(())
        })?;
        Ok(Some(digest))
    })?;
    document.revision = Some(revision(&document.toml));
    Ok(document)
}

fn config_problems(problems: Vec<ConfigProblem>) -> Refusal {
    let mut reason = String::from("configuration problems:");
    for problem in &problems {
        reason.push_str(&format!("\n{problem}"));
    }
    Refusal {
        reason,
        next: Vec::new(),
        problems: Some(problems),
    }
}

#[derive(Debug)]
pub(crate) struct StaleRevision;

impl std::fmt::Display for StaleRevision {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Saved configuration changed. Reload it before saving.")
    }
}

impl std::error::Error for StaleRevision {}
