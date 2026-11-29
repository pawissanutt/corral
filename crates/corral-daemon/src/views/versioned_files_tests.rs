use super::*;

#[test]
fn preview_bounds_keep_exact_lines_and_report_unservable_ranges() {
    let long = "é".repeat(FILE_PREVIEW_TEXT_MAX_BYTES / 2);
    let body = format!("first\r\n{long}\nlast");
    let range = |start, end| Some(FileLineRange { start, end });
    let head = preview(body.as_bytes(), None).unwrap();
    assert_eq!(head.text, "first\r\n");
    assert_eq!(head.lines, range(1, 1));
    assert_eq!(head.total_lines, 3);
    assert_eq!(
        preview(body.as_bytes(), range(2, 3)),
        Err(FileUnavailable::TooLarge)
    );
    assert_eq!(preview(body.as_bytes(), range(3, 4)).unwrap().text, "last");
    assert_eq!(
        preview(body.as_bytes(), range(4, 5)),
        Err(FileUnavailable::RangeOutsideFile)
    );
    assert_eq!(preview(b"", None).unwrap().lines, None);
    assert_eq!(
        preview(b"a\0b", None),
        Err(FileUnavailable::UnsupportedPreview)
    );
}

#[cfg(target_os = "linux")]
#[test]
fn versioned_file_navigation_pins_commits_and_reauthorizes_live_links() {
    use std::{fs, os::unix::fs::symlink};

    use corral_engine::{NewTask, Op};
    use corral_protocol::{
        app,
        frame::{Frame, FrameKind},
        rpc,
    };
    use serde_json::json;

    use super::super::tests::git;
    use crate::{
        app::dispatch,
        conn::{Conn, Peer},
        tests::Fixture,
        topics::Subscriptions,
    };

    #[derive(Default)]
    struct Capture(Option<Frame>);
    impl Conn for Capture {
        fn send_frame(&mut self, frame: &Frame) -> Result<()> {
            assert!(self.0.replace(frame.clone()).is_none());
            Ok(())
        }
    }

    let fixture = Fixture::with_repository();
    let shared = fixture.shared();
    let repo = fixture.root().join("repo");
    fs::create_dir(repo.join("src")).unwrap();
    fs::write(repo.join("src/note.txt"), "title\nbase\n").unwrap();
    fs::write(repo.join("src/notebook.txt"), "also found\n").unwrap();
    git(&repo, &["add", "src"]);
    git(&repo, &["commit", "-qm", "Add source files"]);
    let engine = shared.engine().unwrap();
    let task = engine
        .apply(
            Op::New {
                task: NewTask {
                    title: "Read candidate".into(),
                    project: Some("demo".into()),
                    ..Default::default()
                },
            },
            false,
        )
        .unwrap()
        .task
        .unwrap();
    let run = engine
        .apply(
            Op::Dispatch {
                id: task.id,
                profile: None,
                base: None,
                acp_mode: None,
            },
            false,
        )
        .unwrap()
        .run
        .unwrap();

    let call = |peer: Peer, target, etag| {
        let mut capture = Capture::default();
        dispatch::serve(
            &mut capture,
            &peer,
            shared,
            rpc::Request {
                jsonrpc: rpc::JSONRPC.into(),
                id: json!(1),
                method: app::DETAIL_GET.into(),
                params: serde_json::to_value(DetailGet {
                    target,
                    page: None,
                    etag,
                })
                .unwrap(),
            },
            None,
            &mut Subscriptions::new(shared),
        )
        .unwrap();
        let frame = capture.0.unwrap();
        assert_eq!(frame.kind, FrameKind::Control);
        assert!(frame.payload.len() <= app::APP_CONTROL_MAX);
        serde_json::from_slice::<rpc::Response<DetailReply>>(&frame.payload)
            .unwrap()
            .outcome
    };
    let reply = |target, etag| match call(Peer::Unix, target, etag) {
        rpc::ResponseOutcome::Result { result } => {
            assert!(result.next.is_none());
            result
        }
        rpc::ResponseOutcome::Error { error } => panic!("unexpected RPC error: {error:?}"),
    };
    let get = |target| match reply(target, None).body.unwrap() {
        DetailBody::VersionedFile(detail) => detail,
        other => panic!("expected versioned file detail, got {other:?}"),
    };
    let project = "demo";
    let pin = |selection| DetailRef::FileVersion {
        project: project.into(),
        selection,
    };
    let branch = || {
        pin(FileVersionSelection::Branch {
            branch: Some("main".into()),
        })
    };
    let resolve = |target| match get(target) {
        VersionedFileDetail::Resolved { source, .. } => source,
        other => panic!("expected source, got {other:?}"),
    };
    let target = |source: &FileSource, path: &str, lines| VersionedFileTarget {
        project: project.into(),
        source: source.clone(),
        path: path.into(),
        lines,
    };
    let request = |source: &FileSource, path: &str, operation| DetailRef::VersionedFile {
        target: target(source, path, None),
        operation,
    };
    let note = "src/note.txt";
    let line_request = |source: &FileSource| DetailRef::VersionedFile {
        target: target(source, note, Some(FileLineRange { start: 2, end: 2 })),
        operation: VersionedFileOperation::Preview,
    };
    let no_range = VersionedFileOperation::Preview;
    let expect_text = |source: &FileSource, target, expected| match get(target) {
        VersionedFileDetail::Preview { target, preview } => {
            assert_eq!(&target.source, source);
            assert_eq!(preview.text, expected);
        }
        other => panic!("expected text, got {other:?}"),
    };
    let unavailable = |reason| VersionedFileDetail::Unavailable { reason };
    let base = resolve(branch());
    assert_eq!(
        base,
        FileSource::Commit {
            sha: run.base_sha.clone()
        }
    );
    fs::write(run.worktree.join(note), "title\ncandidate\n").unwrap();
    git(&run.worktree, &["add", note]);
    git(&run.worktree, &["commit", "-qm", "Candidate"]);
    let output = std::process::Command::new("git")
        .current_dir(&run.worktree)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let sha = String::from_utf8(output.stdout).unwrap().trim().to_owned();
    git(&repo, &["reset", "--hard", &sha]);
    let candidate = resolve(branch());
    assert_eq!(candidate, FileSource::Commit { sha });
    assert_ne!(base, candidate);
    expect_text(&base, line_request(&base), "base\n");
    expect_text(&candidate, line_request(&candidate), "candidate\n");
    assert!(
        matches!(get(request(&base, "src", VersionedFileOperation::List)),
        VersionedFileDetail::Directory { listing, .. } if !listing.truncated && listing.entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>() == ["note.txt", "notebook.txt"])
    );
    assert!(
        matches!(get(request(&base, "", VersionedFileOperation::Search { query: "SRC/NOTE".into(), limit: 1 })),
        VersionedFileDetail::Search { matches, .. } if matches.truncated && matches.paths == [note])
    );

    // Ad hoc Build names are reusable and their records do not bind a checkout inode.
    assert_eq!(
        get(pin(FileVersionSelection::Worktree {
            session: "B-1".into()
        })),
        unavailable(FileUnavailable::AccessRefused)
    );
    let session = format!("{}/{}", run.task, run.id);
    let live = resolve(pin(FileVersionSelection::Worktree { session }));
    fs::write(run.worktree.join(note), "title\ndirty\n").unwrap();
    fs::write(run.worktree.join("local.txt"), "untracked\n").unwrap();
    symlink(repo.join(note), run.worktree.join("outside-link")).unwrap();
    fs::hard_link(repo.join(note), run.worktree.join("shared-link")).unwrap();
    let VersionedFileDetail::Directory { listing, .. } =
        get(request(&live, "", VersionedFileOperation::List))
    else {
        panic!("expected live directory");
    };
    assert!(
        listing
            .entries
            .iter()
            .any(|entry| entry.name == "local.txt")
    );
    assert!(
        !listing
            .entries
            .iter()
            .any(|entry| matches!(entry.name.as_str(), "outside-link" | "shared-link"))
    );
    expect_text(&live, line_request(&live), "dirty\n");
    expect_text(
        &live,
        request(&live, "local.txt", no_range.clone()),
        "untracked\n",
    );
    assert!(
        matches!(get(request(&live, "", VersionedFileOperation::Search { query: "local.txt".into(), limit: 1 })),
        VersionedFileDetail::Search { matches, .. } if matches.paths == ["local.txt"])
    );
    // An inaccessible first-ranked name must not consume the only result slot.
    for path in ["C:note", "src/C:note"] {
        fs::write(run.worktree.join(path), "candidate for search\n").unwrap();
    }
    assert!(
        matches!(get(request(&live, "", VersionedFileOperation::Search { query: "C:note".into(), limit: 1 })),
        VersionedFileDetail::Search { matches, .. } if matches.paths == ["src/C:note"] && !matches.truncated)
    );
    assert_eq!(
        get(request(&base, "local.txt", no_range.clone())),
        unavailable(FileUnavailable::MissingPath)
    );
    for source in [&base, &live] {
        for path in [
            "../repo/src/note.txt",
            "/etc/passwd",
            "C:/Windows/file",
            ".git/config",
        ] {
            assert_eq!(
                get(request(source, path, no_range.clone())),
                unavailable(FileUnavailable::AccessRefused)
            );
        }
    }
    for link in ["outside-link", "shared-link"] {
        assert_eq!(
            get(request(&live, link, no_range.clone())),
            unavailable(FileUnavailable::AccessRefused)
        );
    }
    assert_eq!(
        get(line_request(&FileSource::Commit {
            sha: "0".repeat(40)
        })),
        unavailable(FileUnavailable::MissingVersion)
    );
    let mut wrong_project = line_request(&live);
    let DetailRef::VersionedFile { target, .. } = &mut wrong_project else {
        unreachable!()
    };
    // A different configured project alias of the same repository still isn't this run's project.
    let mut config = fs::read_to_string(fixture.root().join(".corral-next/corral.toml")).unwrap();
    config.push_str("\n[projects.alias]\npath = 'repo'\n");
    fs::write(fixture.root().join(".corral-next/corral.toml"), config).unwrap();
    target.project = "alias".into();
    assert_eq!(
        get(wrong_project),
        unavailable(FileUnavailable::AccessRefused)
    );
    assert!(
        matches!(call(Peer::Tcp("127.0.0.1:1".parse().unwrap()), line_request(&base), None),
        rpc::ResponseOutcome::Error { error } if error.code == rpc::ErrorCode::Unauthenticated)
    );

    let etag = reply(line_request(&live), None).etag;
    let reader = shared.engine().unwrap();
    let DetailRef::VersionedFile { target, operation } = line_request(&live) else {
        unreachable!()
    };
    let FileSource::Worktree { session, identity } = &target.source else {
        unreachable!()
    };
    engine
        .store
        .transaction(|store| {
            // Match fresh retry's ordering: end the run in an uncommitted WAL transaction,
            // then change bytes in the same checkout inode before publishing new ownership.
            let mut ended = run.clone();
            ended.ended = Some(jiff::Timestamp::now());
            store.update_run(&ended)?;
            fs::write(run.worktree.join(note), "title\nsuccessor bytes\n")?;
            assert_eq!(
                super::live(
                    shared,
                    &reader,
                    project,
                    &repo,
                    session,
                    Some((&target, &operation, identity))
                ),
                Err(FileUnavailable::VersionBusy),
            );
            Ok(())
        })
        .unwrap();
    // Checkout and HEAD still exist; an expired deep link (even conditional) must read neither.
    assert_eq!(
        reply(line_request(&live), Some(etag)).body,
        Some(DetailBody::VersionedFile(unavailable(
            FileUnavailable::MissingVersion
        )))
    );
}
