use corral_protocol::app::VERSIONED_FILES_V1;
use corral_protocol::detail::{
    DetailBody, FileLineRange, FileSource, FileUnavailable, TextFilePreview, VersionedFileDetail,
};

use super::preview::{self, Body, Offer};
use super::*;
use crate::model::address::{Place, Shown};
use crate::model::daemon::{DetailCache, Feed, detail_key};
use crate::model::{Destination, Form, Id, Live, NavState, TaskTab};

const SHA: &str = "3f9d2e17c5a04b8e9d61f0a2b7c4e5d6a8b9c0d1";

fn pinned(lines: Option<(u32, u32)>) -> FileTarget {
    FileTarget::new(
        "my.site",
        Version::Commit(SHA.into()),
        "src/artifacts/title.rs",
        lines,
    )
}

fn served(target: &FileTarget, body: VersionedFileDetail) -> Feed {
    let mut feed = Feed::default();
    feed.capabilities.insert(VERSIONED_FILES_V1.into());
    let read = preview::read(target);
    feed.details.insert(
        detail_key(&read),
        DetailCache {
            transcript_seams: Default::default(),
            target: read,
            pages: Vec::new(),
            loading: false,
            stale: false,
            error: None,
            merged: Some(DetailBody::VersionedFile(body)),
        },
    );
    feed
}

/// A copied link must reopen exactly the commit, path and lines it was copied at, whatever the
/// names hold (a dot would make a web host serve a file; a branch has slashes), and an address
/// that escapes the repository or names a moving ref as a commit must name nothing.
#[test]
fn a_file_link_round_trips_to_its_exact_version_and_refuses_escapes() {
    let commit = pinned(Some((16, 20)));
    let live = FileTarget::new(
        "corral",
        Version::Live {
            session: "T-12_R1".into(),
            identity: "wt/1.2".into(),
        },
        "NOTES.md",
        Some((18, 18)),
    );
    let branch = FileTarget::new(
        "corral",
        Version::Branch("release/0.9".into()),
        "a.rs",
        None,
    );
    for target in [commit, live, branch] {
        let path = target.path();
        assert!(!path.contains('.'), "{path}");
        let place = Place::parse(&format!("/{path}"));
        assert_eq!(place, Some(Place::File(target.clone())), "{path}");
        let url = format!("https://corral.test/{path}#x");
        assert_eq!(link(&url).map(|link| link.target), Some(target));
    }
    for path in [
        format!("file/corral/commit/{SHA}/src/%2E%2E/secret"),
        "file/corral/commit/main/src/lib%2Ers".into(),
        format!("file/corral/commit/{SHA}/"),
    ] {
        assert_eq!(Place::parse(&path), None, "{path}");
    }
    let text = format!("see (/file/corral/commit/{SHA}/a%2Ers?lines=3), and /file/corral/head/b.");
    let found = links_in(&text);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].target.lines, Some((3, 3)));
}

/// An absolute link names its host's project: opened against this daemon it could show another
/// project of the same name. Only rooted links and this page's own origin open in place.
#[test]
fn only_rooted_and_same_origin_links_open_in_place() {
    let path = pinned(None).path();
    let here = Some("https://Corral.test:8790");
    let same = link(&format!("https://corral.test:8790/{path}")).expect("a file link");
    let other = link(&format!("https://other.test/{path}")).expect("a file link");
    let rooted = link(&format!("/{path}")).expect("a file link");
    assert!(same.opens_here(here) && rooted.opens_here(here) && rooted.opens_here(None));
    assert!(!other.opens_here(here) && !same.opens_here(None));
    let default_port = link(&format!("https://corral.test:443/{path}")).expect("a file link");
    assert!(default_port.opens_here(Some("https://corral.test")));
    // A browser goes to evil.test for both: neither may pass as this page's own link.
    for spoof in [
        "https://evil.test\\@corral.test",
        "https://evil.test@corral.test",
    ] {
        assert!(link(&format!("{spoof}/{path}")).is_none_or(|link| !link.opens_here(here)));
    }
}

/// A disconnect keeps the last body, marked stale and no longer loading: a selection must not
/// pin to the HEAD of before, and a live worktree's retained bytes must not read as current.
#[test]
fn bytes_kept_across_a_disconnect_are_neither_pinned_nor_shown_as_current() {
    let head = pinned(None).at(Version::Head);
    let mut feed = served(
        &head,
        VersionedFileDetail::Resolved {
            project: head.project.clone(),
            source: FileSource::Commit { sha: SHA.into() },
        },
    );
    feed.mark_stale();
    assert_eq!(preview::resolved(&feed, &head), None);
    assert!(matches!(
        preview::preview(&feed, &head).body,
        Body::Unavailable {
            offer: Some(Offer::Retry(_)),
            ..
        }
    ));

    let live = pinned(None).at(Version::Live {
        session: "T-10_R1".into(),
        identity: "wt".into(),
    });
    let mut feed = served(
        &live,
        VersionedFileDetail::Preview {
            target: preview::read_target(&live).expect("pinned"),
            preview: TextFilePreview {
                text: "old bytes\n".into(),
                lines: Some(FileLineRange { start: 1, end: 1 }),
                total_lines: 1,
            },
        },
    );
    feed.mark_stale();
    // Reconnecting asks again while the old bytes still show: they stay marked.
    for cache in feed.details.values_mut() {
        cache.loading = true;
    }
    let Body::Lines { note, .. } = preview::preview(&feed, &live).body else {
        panic!("retained lines");
    };
    assert!(note.is_some_and(|note| note.contains("connection dropped")));
}

/// Leaving a file must return to the page it was opened over as that page was, on every form,
/// and a file opened by link alone leaves the destination it was opened at.
#[test]
fn back_from_a_file_returns_to_the_page_under_it() {
    let shown = Shown {
        phone_section: None,
        phone_list: None,
    };
    for form in [Form::Desktop, Form::Phone] {
        let mut nav = NavState::new(form);
        nav.go(Destination::Tasks);
        nav.open_live(Live::Task(Id::from("T-10")));
        nav.task_tab = TaskTab::History;
        let under = Place::of(&nav, form, shown);
        nav.open_file(pinned(Some((18, 18))));
        assert_eq!(nav.live(), Some(&Live::Task(Id::from("T-10"))));
        assert!(matches!(Place::of(&nav, form, shown), Place::File(_)));
        // Another version of the same file replaces it rather than stacking.
        nav.open_file(pinned(None).at(Version::Head));
        nav.back();
        assert_eq!(Place::of(&nav, form, shown), under);
        assert_eq!(nav.task_tab, TaskTab::History);
    }
    let mut nav = NavState::new(Form::Desktop);
    nav.go(Destination::Usage);
    Place::parse(&pinned(None).path())
        .expect("a file address")
        .open(&mut nav);
    nav.back();
    assert_eq!((nav.destination, nav.pages.len()), (Destination::Usage, 0));
}

/// The requested lines must be the marked ones, lines past the end must be said rather than
/// silently dropped, and a missing version must offer HEAD only as an explicit step.
#[test]
fn a_preview_marks_its_lines_and_says_what_it_cannot_show() {
    let target = pinned(Some((18, 25)));
    let feed = served(
        &target,
        VersionedFileDetail::Preview {
            target: preview::read_target(&target).expect("pinned"),
            preview: TextFilePreview {
                text: "a\nb\nc\nd\ne\nf\ng\n".into(),
                lines: Some(FileLineRange { start: 14, end: 20 }),
                total_lines: 20,
            },
        },
    );
    let shown = preview::preview(&feed, &target);
    let Body::Lines { lines, note } = &shown.body else {
        panic!("lines: {:?}", shown.body);
    };
    let marked: Vec<u32> = lines
        .iter()
        .filter(|l| l.marked)
        .map(|l| l.number)
        .collect();
    assert_eq!(marked, [18, 19, 20]);
    assert!(
        note.as_deref().is_some_and(|n| n.contains("21")),
        "{note:?}"
    );
    assert!(!shown.live);
    assert!(
        shown
            .link
            .is_some_and(|link| !link.live && link.path.contains(SHA))
    );

    // A line just past the end reads the context before it: the overrun must still be said.
    let past = pinned(Some((21, 21)));
    let feed = served(
        &past,
        VersionedFileDetail::Preview {
            target: preview::read_target(&past).expect("pinned"),
            preview: TextFilePreview {
                text: "a\nb\nc\nd\n".into(),
                lines: Some(FileLineRange { start: 17, end: 20 }),
                total_lines: 20,
            },
        },
    );
    let Body::Lines { note, .. } = preview::preview(&feed, &past).body else {
        panic!("lines");
    };
    assert!(note.is_some_and(|n| n.contains("20 lines")));

    let missing = served(
        &target,
        VersionedFileDetail::Unavailable {
            reason: FileUnavailable::MissingVersion,
        },
    );
    let Body::Unavailable { offer, .. } = preview::preview(&missing, &target).body else {
        panic!("unavailable");
    };
    assert_eq!(offer, Some(Offer::Current(target.at(Version::Head))));
    let outside = served(
        &target,
        VersionedFileDetail::Unavailable {
            reason: FileUnavailable::RangeOutsideFile,
        },
    );
    let Body::Unavailable { offer, .. } = preview::preview(&outside, &target).body else {
        panic!("unavailable");
    };
    assert_eq!(offer, Some(Offer::FromStart(target.from_start())));
}

/// A branch is read once: the preview pins to the commit it resolved to, so a copied link
/// keeps naming those bytes after the branch moves.
#[test]
fn a_resolved_selection_pins_its_exact_version() {
    let head = FileTarget::new("corral", Version::Head, "a.rs", Some((1, 1)));
    let feed = served(
        &head,
        VersionedFileDetail::Resolved {
            project: "corral".into(),
            source: FileSource::Commit { sha: SHA.into() },
        },
    );
    assert_eq!(
        preview::resolved(&feed, &head),
        Some(Version::Commit(SHA.into()))
    );
    assert!(preview::preview(&feed, &head).link.is_none());
}

/// corrald pins a run's worktree under `T-12/R1`; the app's session is `T-12_R1`.
#[test]
fn a_pinned_worktree_names_the_apps_session() {
    assert_eq!(preview::run_key("T-12/R1"), "T-12_R1");
    assert_eq!(preview::run_key("T-12_R1"), "T-12_R1");
}
