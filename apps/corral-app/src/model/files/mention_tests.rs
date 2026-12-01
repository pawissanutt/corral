use super::*;

fn found(text: &str) -> Vec<(String, Option<(u32, u32)>)> {
    mentions_in(text)
        .into_iter()
        .map(|mention| (mention.path, mention.lines))
        .collect()
}

/// The line forms agents write, with the sentence's punctuation beside them, are read as the
/// path and lines; URLs, host paths, citations, versions and abbreviations are not paths.
#[test]
fn paths_and_line_forms_are_told_from_urls_citations_and_words() {
    let text = "Fixed (src/lib.rs:18), see `crates/a/src/x.rs#L18-L24`; docs/guide.md#usage. \
                Also src/main.rs:7:3, ./src/root.rs:2, .github/ci.yml,scripts/install:9 and \
                lib.rs. Not src/x.rs:4:y, https://a.test/src/b.rs, /etc/hosts.conf, \
                T-12:3, T-12:3#goal, v0.4.0, e.g. and/or, ../up.rs or 1.5/2.0.";
    assert_eq!(
        found(text),
        [
            ("src/lib.rs".to_owned(), Some((18, 18))),
            ("crates/a/src/x.rs".to_owned(), Some((18, 24))),
            ("docs/guide.md".to_owned(), None),
            ("src/main.rs".to_owned(), Some((7, 7))),
            ("src/root.rs".to_owned(), Some((2, 2))),
            (".github/ci.yml".to_owned(), None),
            ("scripts/install".to_owned(), Some((9, 9))),
            ("lib.rs".to_owned(), None),
        ]
    );
}

/// A text without a recorded version opens nothing until asked; a bare name asks which file;
/// a path at a recorded version opens as written.
#[test]
fn the_origin_decides_what_is_asked_before_a_file_shows() {
    let path = mention("src/lib.rs:18").unwrap();
    let bare = mention("lib.rs").unwrap();
    let rooted = mention("./lib.rs").unwrap();
    assert!(!rooted.bare() && Mention::from_url(&rooted.url()) == Some(rooted));
    assert_eq!(
        Origin::new("corral", None).target(&bare).ask,
        Some(Ask::VersionThenName)
    );
    let unrecorded = Origin::new("corral", None);
    assert_eq!(unrecorded.target(&path).ask, Some(Ask::Version));
    let live = Origin::new("corral", Some(Version::Worktree("T-1_R1".into())));
    let opened = live.target(&path);
    assert_eq!((opened.ask, opened.lines), (None, Some((18, 18))));
    assert_eq!(live.target(&bare).ask, Some(Ask::Name));
    assert_eq!(Mention::from_url(&path.url()), Some(path));
}

#[test]
fn session_mentions_use_the_recorded_code_or_build_project() {
    let mut feed = crate::model::preview::feed(0, String::new(), String::new(), None);
    let path = mention("crates/corral-daemon/src/config/acp_probe.rs:18-24").unwrap();
    for (scope, project) in [("B-code", "corral"), ("B-k2a1/child/helper", "site")] {
        let target = session_origin(&feed, scope).unwrap().target(&path);
        assert_eq!(
            target,
            FileTarget::new(project, Version::Head, &path.path, Some((18, 24)))
                .asking(Some(Ask::Version))
        );
    }
    feed.assistants
        .get_mut("B-code")
        .unwrap()
        .build
        .as_mut()
        .unwrap()
        .project = None;
    assert!(session_origin(&feed, "B-code").is_none());
    assert!(session_origin(&feed, "A-7").is_none());
}

/// A submission's `sha` and a bound verdict's `candidate` are recorded revisions; a review
/// check's notes resolve at its own verdict's revision (same run and round), never at another.
#[test]
fn recorded_revisions_come_from_the_event_that_recorded_them() {
    use corral_protocol::detail::{DetailBody, DetailRef, TaskDetail};
    use corral_types::{Actor, Check, CheckKind, CheckResult, Event, EventKind, Task};

    use crate::model::daemon::{DetailCache, Feed, detail_key};

    let reviewed = "a".repeat(40);
    let verdict = |run: &str, round: u32, candidate: &str| Event {
        seq: 1,
        ts: jiff::Timestamp::UNIX_EPOCH,
        task: Some("T-1".into()),
        project: Some("corral".into()),
        run: Some(run.into()),
        kind: EventKind::Verdict,
        actor: Actor::Reviewer,
        detail: serde_json::json!({"approve": true, "round": round, "candidate": candidate, "notes": "ok", "project": "corral"}),
    };
    assert_eq!(
        recorded(&verdict("R2", 0, &reviewed).detail),
        Some(Version::Commit(reviewed.clone()))
    );
    assert_eq!(recorded(&serde_json::json!({"head": reviewed})), None);
    // A submission made in `corral` keeps that project after the task moves to `site`; a
    // commit without its project names no version rather than one in the project now.
    let empty = Feed::default();
    assert_eq!(
        recorded_origin(
            &empty,
            "T-1",
            &serde_json::json!({"sha": reviewed, "project": "corral"}),
            Some("site")
        ),
        Some(Origin::new(
            "corral",
            Some(Version::Commit(reviewed.clone()))
        ))
    );
    assert_eq!(
        recorded_origin(
            &empty,
            "T-1",
            &serde_json::json!({"sha": reviewed}),
            Some("site")
        ),
        Some(Origin::new("site", None))
    );

    let target = DetailRef::Task { id: "T-1".into() };
    let mut feed = Feed::default();
    feed.details.insert(
        detail_key(&target),
        DetailCache {
            transcript_seams: Default::default(),
            target,
            pages: Vec::new(),
            loading: false,
            stale: false,
            error: None,
            merged: Some(DetailBody::Task(TaskDetail {
                pending_review_verdict: None,
                gate_attempt: None,
                task: Task {
                    id: "T-1".into(),
                    project: Some("corral".into()),
                    ..Task::default()
                },
                runs: Vec::new(),
                checks: Vec::new(),
                artifacts: Vec::new(),
                events: vec![
                    verdict("R2", 0, &reviewed),
                    verdict("R3", 1, &"b".repeat(40)),
                ],
            })),
        },
    );
    let check = |run: Option<&str>, round: u32| Check {
        task: "T-1".into(),
        kind: CheckKind::Review,
        key: round.to_string(),
        result: CheckResult::Pass,
        notes: Some("ok".into()),
        log: None,
        by: Actor::Reviewer,
        at: jiff::Timestamp::UNIX_EPOCH,
        round: Some(round),
        run: run.map(str::to_owned),
    };
    let at = |check: Check| check_origin(&feed, &check).and_then(|origin| origin.version);
    assert_eq!(at(check(Some("R2"), 0)), Some(Version::Commit(reviewed)));
    // Another round of the same run, or an owner's check without a run, records none.
    assert_eq!(at(check(Some("R2"), 1)), None);
    assert_eq!(at(check(None, 0)), None);
    // The same run and round written apart from the verdict (other notes) is not its occurrence.
    let mut other = check(Some("R2"), 0);
    other.notes = Some("an older round's notes".into());
    assert_eq!(at(other), None);
}

/// An older verdict without its project resolves only through the exact submission its request
/// names: two submissions of the same commit in two projects are never chosen between by commit.
#[test]
fn an_older_verdict_resolves_through_its_requests_own_submission() {
    use corral_protocol::detail::{DetailBody, DetailRef, TaskDetail};
    use corral_types::{Actor, Event, EventKind, Task};

    use crate::model::daemon::{DetailCache, Feed, detail_key};

    let sha = "d".repeat(40);
    let done = |seq: u64, project: &str| Event {
        seq,
        ts: jiff::Timestamp::UNIX_EPOCH,
        task: Some("T-1".into()),
        project: Some("site".into()),
        run: Some("R1".into()),
        kind: EventKind::Done,
        actor: Actor::Agent,
        detail: serde_json::json!({"sha": sha, "project": project}),
    };
    let target = DetailRef::Task { id: "T-1".into() };
    let mut feed = Feed::default();
    feed.details.insert(
        detail_key(&target),
        DetailCache {
            transcript_seams: Default::default(),
            target,
            pages: Vec::new(),
            loading: false,
            stale: false,
            error: None,
            merged: Some(DetailBody::Task(TaskDetail {
                pending_review_verdict: None,
                gate_attempt: None,
                task: Task {
                    id: "T-1".into(),
                    project: Some("site".into()),
                    ..Task::default()
                },
                runs: Vec::new(),
                checks: Vec::new(),
                artifacts: Vec::new(),
                events: vec![done(5, "corral"), done(9, "site")],
            })),
        },
    );
    let verdict = |request: Option<String>| {
        let mut detail = serde_json::json!({"candidate": sha});
        if let Some(request) = request {
            detail["request"] = serde_json::json!(request);
        }
        recorded_origin(&feed, "T-1", &detail, Some("site"))
    };
    let at = |project: &str| Some(Origin::new(project, Some(Version::Commit(sha.clone()))));
    assert_eq!(verdict(Some(format!("5-0-{sha}"))), at("corral"));
    assert_eq!(verdict(Some(format!("9-1-{sha}"))), at("site"));
    // No request, or one naming a submission not loaded: not recorded, never a guess.
    assert_eq!(verdict(None), Some(Origin::new("site", None)));
    assert_eq!(
        verdict(Some(format!("7-0-{sha}"))),
        Some(Origin::new("site", None))
    );
}
