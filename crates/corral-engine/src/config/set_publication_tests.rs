use std::{fs, time::UNIX_EPOCH};

use anyhow::{Result, bail};

use super::{
    FileChange, MAIN, PublicationWitness, discard_proposal_temp, proposal_published,
    read_proposal_base, revision, write, write_proposal,
};

const ID: &str = "0123456789abcdef0123456789abcdef";
const BEFORE: &str = "[limits]\nrunning = 7\n";
const CANDIDATE: &str = "[limits]\nrunning = 8\n";
const FRAGMENT: &str = "config/limits.toml";

#[test]
fn arm_error_preserves_the_durable_source_until_discard() -> Result<()> {
    let root = tempfile::tempdir()?;
    let state = root.path().join(".corral-next");
    fs::create_dir_all(state.join("config"))?;
    fs::write(state.join(MAIN), "")?;
    fs::write(state.join(FRAGMENT), BEFORE)?;
    let change = FileChange {
        name: FRAGMENT.into(),
        text: Some(CANDIDATE.into()),
    };
    let (files, base) = read_proposal_base(&state)?;
    let mut persisted = None;
    let err = write_proposal(
        &state,
        &revision(&files),
        &base,
        &change,
        ID,
        |witness| {
            persisted = Some(serde_json::to_vec(&witness)?);
            bail!("injected post-arm failure");
        },
        || panic!("an arm error must stop before exchange"),
    )
    .unwrap_err();
    assert_eq!(err.to_string(), "injected post-arm failure");
    let witness: PublicationWitness = serde_json::from_slice(&persisted.unwrap())?;
    assert_eq!(
        proposal_published(&state, FRAGMENT, ID, &witness)?,
        Some(false)
    );
    assert_eq!(fs::read_to_string(state.join(FRAGMENT))?, BEFORE);
    assert_eq!(fs::read_dir(state.join("config"))?.count(), 1);
    let marker = state.join(format!(".proposal-{ID}.tmp"));
    assert!(marker.is_file());

    // The simulated journal is now terminal. Cleanup is not evidence of publication.
    discard_proposal_temp(&state, FRAGMENT, ID)?;
    discard_proposal_temp(&state, FRAGMENT, ID)?;
    assert_eq!(proposal_published(&state, FRAGMENT, ID, &witness)?, None);
    assert!(!marker.exists());
    assert_eq!(fs::read_to_string(state.join(FRAGMENT))?, BEFORE);
    Ok(())
}

#[test]
fn exchanged_marker_remains_proven_after_another_save() -> Result<()> {
    let root = tempfile::tempdir()?;
    let state = root.path().join(".corral-next");
    fs::create_dir_all(state.join("config"))?;
    fs::write(state.join(MAIN), "")?;
    fs::write(state.join(FRAGMENT), BEFORE)?;
    let change = FileChange {
        name: FRAGMENT.into(),
        text: Some(CANDIDATE.into()),
    };
    let (files, base) = read_proposal_base(&state)?;
    let before_revision = revision(&files);
    let mut witness = None;
    let saved_revision = write_proposal(
        &state,
        &before_revision,
        &base,
        &change,
        ID,
        |armed| {
            witness = Some(armed);
            Ok(())
        },
        || Ok(()),
    )?;
    assert_eq!(fs::read_to_string(state.join(FRAGMENT))?, CANDIDATE);

    write(
        &state,
        &saved_revision,
        &[FileChange {
            name: FRAGMENT.into(),
            text: Some(BEFORE.into()),
        }],
    )?;
    let (files, latest) = read_proposal_base(&state)?;
    assert_eq!(revision(&files), before_revision);
    assert_ne!(latest, base);
    let err = write_proposal(
        &state,
        &before_revision,
        &base,
        &change,
        ID,
        |_| panic!("a stale base must not arm"),
        || panic!("a stale base must not reach exchange"),
    )
    .unwrap_err();
    assert!(err.is::<super::StaleRevision>(), "{err:#}");
    assert_eq!(
        proposal_published(&state, FRAGMENT, ID, &witness.unwrap())?,
        Some(true)
    );
    Ok(())
}

#[test]
fn replaced_fragment_directory_cannot_prove_publication() -> Result<()> {
    let root = tempfile::tempdir()?;
    let state = root.path().join(".corral-next");
    fs::create_dir_all(state.join("config"))?;
    fs::write(state.join(MAIN), "")?;
    fs::write(state.join(FRAGMENT), BEFORE)?;
    let change = FileChange {
        name: FRAGMENT.into(),
        text: Some(CANDIDATE.into()),
    };
    // Make the later in-place edits' timestamps distinct even on coarse filesystems.
    fs::File::open(state.join(FRAGMENT))?.set_modified(UNIX_EPOCH)?;
    let (files, base) = read_proposal_base(&state)?;
    let mut witness = None;
    // Simulate byte-identical restoration while the daemon is persisting the witness.
    let err = write_proposal(
        &state,
        &revision(&files),
        &base,
        &change,
        ID,
        |armed| {
            witness = Some(armed);
            fs::write(state.join(FRAGMENT), "[limits]\nrunning = 9\n")?;
            fs::write(state.join(FRAGMENT), BEFORE)?;
            Ok(())
        },
        || panic!("the snapshot check must precede the final guard"),
    )
    .unwrap_err();
    assert!(err.is::<super::StaleRevision>(), "{err:#}");
    let witness = witness.unwrap();
    assert_eq!(
        proposal_published(&state, FRAGMENT, ID, &witness)?,
        Some(false)
    );

    fs::rename(state.join("config"), state.join("old-config"))?;
    assert_eq!(proposal_published(&state, FRAGMENT, ID, &witness)?, None);
    fs::create_dir(state.join("config"))?;
    assert_eq!(proposal_published(&state, FRAGMENT, ID, &witness)?, None);
    Ok(())
}
