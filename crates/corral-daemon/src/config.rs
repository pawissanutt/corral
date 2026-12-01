//! Validate and publish a revision-checked edit to the configuration set.
use std::path::Path;

use anyhow::{Context, Result, ensure};
use corral_engine::{
    Config, Refusal, Store,
    config::set::{self, ConfigFile, FileChange},
    refuse,
};
use corral_protocol::config::{ConfigDocument, ConfigFileDocument};
use corral_types::ConfigProblem;

use crate::state::Shared;

pub(crate) mod acp_probe;
pub(crate) mod pi_hosted_tool_models;
pub(crate) mod pi_hosted_tools;
pub(crate) mod pi_skills;
pub(crate) mod pi_startup;
pub(crate) mod preview;
pub(crate) mod project;
mod proposal_candidate;
pub(crate) mod proposals;

pub(crate) use set::StaleRevision;

const MAIN: &str = "corral.toml";

pub(crate) fn fingerprint(root: &Path) -> Result<Option<[u8; 32]>> {
    let state = root.join(crate::STATE_DIR);
    let files = match set::read(&state) {
        Ok(files) => files,
        Err(error)
            if error.downcast_ref::<rustix::io::Errno>() == Some(&rustix::io::Errno::NOENT) =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    if files.first().is_none_or(|file| file.name != MAIN) {
        return Ok(None);
    }
    Ok(Some(revision_digest(&set::revision(&files))?))
}

// The rest of the daemon uses the binary set revision for caches and durable activation.
fn revision_digest(revision: &str) -> Result<[u8; 32]> {
    let mut digest = [0; 32];
    ensure!(
        revision.len() == digest.len() * 2,
        "invalid config revision length"
    );
    for (index, byte) in digest.iter_mut().enumerate() {
        let hex = revision
            .get(index * 2..index * 2 + 2)
            .context("invalid config revision encoding")?;
        *byte = u8::from_str_radix(hex, 16).context("decode config revision")?;
    }
    Ok(digest)
}

pub(crate) fn document_fingerprint(document: &ConfigDocument) -> Result<[u8; 32]> {
    revision_digest(
        document
            .revision
            .as_deref()
            .context("missing configuration revision")?,
    )
}

pub(crate) fn get(shared: &Shared) -> Result<ConfigDocument> {
    get_at(shared.root())
}

pub(crate) fn get_at(root: &Path) -> Result<ConfigDocument> {
    get_in(&root.join(crate::STATE_DIR))
}

pub(crate) fn get_in(state_dir: &Path) -> Result<ConfigDocument> {
    let files = set::read(state_dir)?;
    let revision = set::revision(&files);
    into_document(files, revision)
}

fn into_document(files: Vec<ConfigFile>, revision: String) -> Result<ConfigDocument> {
    let mut files = files.into_iter();
    let main = files
        .next()
        .filter(|file| file.name == MAIN)
        .context("missing corral.toml")?;
    Ok(ConfigDocument {
        toml: main.text,
        revision: Some(revision),
        files: files
            .map(|file| ConfigFileDocument {
                name: file.name,
                toml: file.text,
                delete: false,
            })
            .collect(),
    })
}

pub(crate) fn candidate(document: &ConfigDocument) -> Result<Config, ConfigProblem> {
    let main = ConfigFile {
        name: MAIN.into(),
        text: document.toml.clone(),
    };
    let files: Vec<_> = std::iter::once(main)
        .chain(
            document
                .files
                .iter()
                .filter(|file| !file.delete)
                .map(|file| ConfigFile {
                    name: file.name.clone(),
                    text: file.toml.clone(),
                }),
        )
        .collect();
    set::parse(&files)
}

pub(crate) fn put(shared: &Shared, document: ConfigDocument) -> Result<ConfigDocument> {
    save(shared, document, None)
}

fn file_changes(toml: String, files: Vec<ConfigFileDocument>) -> Vec<FileChange> {
    std::iter::once(FileChange {
        name: MAIN.into(),
        text: Some(toml),
    })
    .chain(files.into_iter().map(|file| FileChange {
        name: file.name,
        text: (!file.delete).then_some(file.toml),
    }))
    .collect()
}

fn saved_files(state: &Path) -> Result<Vec<ConfigFile>> {
    let files = set::read(state)?;
    ensure!(
        files.first().is_some_and(|file| file.name == MAIN),
        "missing corral.toml"
    );
    Ok(files)
}

fn draft_files(files: &[ConfigFile], changes: &[FileChange]) -> Result<Vec<ConfigFile>, Refusal> {
    set::apply_changes(files, changes).map_err(|error| Refusal {
        reason: format!("{error:#}"),
        next: Vec::new(),
        problems: None,
    })
}

fn validate_draft(
    root: &Path,
    files: &[ConfigFile],
    changes: &[FileChange],
) -> Result<(Vec<ConfigFile>, Config), Refusal> {
    let next = draft_files(files, changes)?;
    let config = Config::check_files(root, &next).map_err(config_problems)?;
    Ok((next, config))
}

fn save(
    shared: &Shared,
    document: ConfigDocument,
    new_project: Option<&str>,
) -> Result<ConfigDocument> {
    let changes = file_changes(document.toml, document.files);
    publish(
        shared,
        document.revision.as_deref(),
        &changes,
        new_project,
        None,
        set::write,
    )
}

/// The shared save path for Settings, registration, and a bound owner decision.
fn publish(
    shared: &Shared,
    expected: Option<&str>,
    changes: &[FileChange],
    new_project: Option<&str>,
    bound_candidate: Option<(&str, u64)>,
    write: impl FnOnce(&Path, &str, &[FileChange]) -> Result<String>,
) -> Result<ConfigDocument> {
    let state = shared.root().join(crate::STATE_DIR);
    // Invalid requests must not acquire the automation fence and revoke admissions.
    let files = saved_files(&state)?;
    let (next, candidate) = validate_draft(shared.root(), &files, changes)?;
    let expected = expected.ok_or_else(|| {
        refuse(
            "Missing saved configuration revision. Reload it before saving.",
            vec![],
        )
    })?;
    let current = set::revision(&files);
    if expected != current {
        return Err(StaleRevision.into());
    }
    let next_revision = set::revision(&next);
    if bound_candidate.is_some_and(|(bound, _)| bound != next_revision || bound == expected) {
        return Err(StaleRevision.into());
    }
    let current = revision_digest(&current)?;
    let digest = revision_digest(&next_revision)?;
    let fence = crate::automation::fence(&state)?;
    let store = Store::open(&state.join("corral.db"))?;
    let mut saved = None;
    // Registration updates read models without waking task sync.
    shared.update_config_fingerprint(new_project.is_none(), || {
        if fingerprint(shared.root())? != Some(current) {
            return Err(StaleRevision.into());
        }
        if let Some((_, generation)) = bound_candidate
            && crate::automation::saved_generation(&state, current)? != generation
        {
            return Err(StaleRevision.into());
        }
        // An immediate transaction excludes event writers through config publication.
        let revision = store.transaction(|store| {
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
            write(&state, expected, changes)
        })?;
        saved = Some(into_document(next, revision)?);
        Ok(Some(digest))
    })?;
    saved.context("configuration save returned no document")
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

#[cfg(test)]
#[path = "tests/config_preview.rs"]
mod preview_tests;

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::{from_value, json};

    use super::*;
    use crate::tests::Fixture;

    const MAIN_TOML: &str = "[defaults]\nprofile = 'split'\n";
    const FRAGMENT: &str = "[profiles.split]\nharness = 'pi'\n";

    #[test]
    fn config_put_writes_main_and_listed_fragment() {
        let fixture = Fixture::new();
        let shared = fixture.shared();
        let before = get(shared).unwrap();
        let request = from_value(
            json!({"revision": before.revision, "toml": MAIN_TOML, "files": [
                {"name": "config/x.toml", "toml": FRAGMENT}
            ]}),
        )
        .unwrap();
        let saved = put(shared, request).unwrap();
        let state = fixture.root().join(crate::STATE_DIR);
        assert_eq!(fs::read_to_string(state.join(MAIN)).unwrap(), MAIN_TOML);
        assert_eq!(
            fs::read_to_string(state.join("config/x.toml")).unwrap(),
            FRAGMENT
        );
        assert_ne!(saved.revision, before.revision);
        assert_eq!(saved.files[0].toml, FRAGMENT);
        assert_eq!(get(shared).unwrap(), saved);
    }

    #[test]
    fn config_put_without_a_file_list_preserves_existing_fragment() {
        let fixture = Fixture::new();
        let shared = fixture.shared();
        let state = fixture.root().join(crate::STATE_DIR);
        fs::create_dir(state.join("config")).unwrap();
        let path = state.join("config/x.toml");
        fs::write(&path, FRAGMENT).unwrap();
        let before = get(shared).unwrap();
        let request = from_value(json!({"revision": before.revision, "toml": MAIN_TOML})).unwrap();
        let saved = put(shared, request).unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), FRAGMENT);
        assert_eq!(saved.files, before.files);
    }
}
