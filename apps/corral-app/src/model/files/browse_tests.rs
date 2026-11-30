use corral_protocol::detail::{DetailBody, SessionFileEntry, SessionFiles, VersionedFileDetail};

use super::*;
use crate::model::daemon::{DetailCache, detail_key};

const A: &str = "1111111111111111111111111111111111111111";
const B: &str = "2222222222222222222222222222222222222222";

fn listing(project: &str, sha: &str, name: &str) -> (DetailRef, DetailBody) {
    let state = State::at(At {
        project: project.into(),
        version: Version::Commit(sha.into()),
        folder: String::new(),
        selected: None,
    });
    let read = list_read(&state, "").expect("pinned");
    let DetailRef::VersionedFile { target, .. } = &read else {
        unreachable!()
    };
    let body = DetailBody::VersionedFile(VersionedFileDetail::Directory {
        target: target.clone(),
        listing: SessionFiles {
            entries: vec![SessionFileEntry {
                name: name.into(),
                directory: false,
            }],
            truncated: false,
        },
    });
    (read, body)
}

fn feed_with(served: &[(DetailRef, DetailBody)]) -> Feed {
    let mut feed = Feed::default();
    feed.capabilities.insert(VERSIONED_FILES_V1.into());
    for (read, body) in served {
        feed.details.insert(
            detail_key(read),
            DetailCache {
                transcript_seams: Default::default(),
                target: read.clone(),
                pages: Vec::new(),
                loading: false,
                stale: false,
                error: None,
                merged: Some(body.clone()),
            },
        );
    }
    feed
}

/// Switching project or version must never show the rows another scope's read served: a
/// listing counts only for the exact project, source and folder the page now browses.
#[test]
fn another_project_or_version_never_shows_the_old_scopes_rows() {
    let feed = feed_with(&[
        listing("corral", A, "lib.rs"),
        listing("site", B, "index.md"),
    ]);
    let mut state = State::at(At {
        project: "corral".into(),
        version: Version::Commit(A.into()),
        folder: String::new(),
        selected: Some("lib.rs".into()),
    });
    assert_eq!(page(&state, &feed).rows[0].name, "lib.rs");

    state.act(Action::Version(Version::Commit(B.into())));
    let shown = page(&state, &feed);
    assert!(shown.rows.is_empty());
    assert_eq!(shown.status, Status::Loading);

    state.act(Action::Follow("site".into()));
    assert_eq!(state.version, Version::Head);
    assert!(state.selected.is_none());
    // A late resolution for the old project never pins the new one.
    state.act(Action::Pin {
        project: "corral".into(),
        from: Version::Head,
        to: Version::Commit(A.into()),
    });
    assert_eq!(state.version, Version::Head);
    state.act(Action::Pin {
        project: "site".into(),
        from: Version::Head,
        to: Version::Commit(B.into()),
    });
    let shown = page(&state, &feed);
    assert_eq!(shown.rows.len(), 1);
    assert_eq!(shown.rows[0].name, "index.md");
}

/// A Files address names the project, the exact version, the folder and the selected file, and
/// reads back to the same place.
#[test]
fn a_files_address_round_trips() {
    let at = At {
        project: "site.v2".into(),
        version: Version::Commit(A.into()),
        folder: "src/a b".into(),
        selected: Some("src/a b/x.rs".into()),
    };
    let path = at.path();
    let (rest, query) = path
        .strip_prefix("insight/files/")
        .and_then(|rest| rest.split_once('?'))
        .expect("files address");
    assert_eq!(At::parse(rest, query), Some(at));
    let root = At {
        project: "corral".into(),
        version: Version::Head,
        folder: String::new(),
        selected: None,
    };
    let path = root.path();
    assert_eq!(
        At::parse(path.strip_prefix("insight/files/").unwrap(), ""),
        Some(root)
    );
}

/// A run's worktree that has gone says so and lists nothing: the page never pins to, or reads,
/// another version in its place.
#[test]
fn an_expired_worktree_shows_no_other_version() {
    let state = State::at(At {
        project: "corral".into(),
        version: Version::Worktree("T-9_R1".into()),
        folder: String::new(),
        selected: Some("src/lib.rs".into()),
    });
    let read = resolve_read(&state).expect("a selection");
    let feed = feed_with(&[(
        read,
        DetailBody::VersionedFile(VersionedFileDetail::Unavailable {
            reason: FileUnavailable::MissingVersion,
        }),
    )]);
    let shown = page(&state, &feed);
    let Status::Unavailable(words, retry) = &shown.status else {
        panic!("{:?}", shown.status);
    };
    assert!(words.contains("T-9_R1's worktree is gone"), "{words}");
    assert!(retry.is_some());
    assert!(shown.rows.is_empty());
    assert_eq!(resolved(&feed, &state), None);
    assert!(state.target("src/lib.rs").is_none());
}
