use super::*;

/// The summary and a report scanned by `done` carry the commit that submission recorded; an
/// artifact attached earlier in the run carries none, and a resubmission's artifacts carry
/// their own commit rather than the first one.
#[test]
fn artifacts_scanned_with_a_submission_carry_its_commit_and_no_other() {
    let mut cx = Fixture::new(&[]);
    cx.engine.config.artifacts.globs.push("report.md".into());
    let id = cx.backlog("publish a report");
    let first = cx.dispatch(&id);
    // Attached by the run itself before it submits: same run, before the Done's scan interval.
    let early = cx
        .engine
        .store
        .transaction(|store| {
            cx.engine.add_artifact_in(
                store,
                crate::artifacts::ArtifactTarget {
                    owner: crate::artifacts::ArtifactOwner::Task(&id),
                    run: Some(&first.id),
                    actor: Actor::Agent,
                    replaces: None,
                    note: Default::default(),
                },
                b"written mid-run\n",
                ArtifactKind::Report,
                "early.md",
            )
        })
        .unwrap();
    let early = early.reference();
    fs::write(first.worktree.join("report.md"), "report\n").unwrap();
    cx.done(&id);
    let first_head = cx
        .engine
        .store
        .get_run(&id, &first.id)
        .unwrap()
        .unwrap()
        .head_sha;
    assert!(first_head.is_some());

    cx.runner
        .set_status(first.session.as_ref().unwrap(), SessionStatus::Gone);
    let second = cx.engine.changes(&id, "resubmit").unwrap().unwrap();
    fs::write(second.worktree.join("report.md"), "report two\n").unwrap();
    cx.done(&id);
    let second_head = cx
        .engine
        .store
        .get_run(&id, &second.id)
        .unwrap()
        .unwrap()
        .head_sha;
    assert_ne!(first_head, second_head);

    let rows = cx.engine.store.list_artifacts(Some(&id)).unwrap();
    let of = |reference: &str| {
        rows.iter()
            .find(|row| row.reference() == reference)
            .and_then(|row| row.revision.clone())
    };
    assert_eq!(of(&early), None);
    let summaries: Vec<_> = rows
        .iter()
        .filter(|row| row.kind == ArtifactKind::Summary)
        .map(|row| row.revision.clone())
        .collect();
    assert_eq!(summaries, [first_head.clone(), second_head.clone()]);
    let reports: Vec<_> = rows
        .iter()
        .filter(|row| row.kind == ArtifactKind::Report && row.reference() != early)
        .map(|row| row.revision.clone())
        .collect();
    assert_eq!(reports, [first_head, second_head.clone()]);
    let summary = rows
        .iter()
        .rfind(|row| row.kind == ArtifactKind::Summary)
        .unwrap();
    let fetched = cx.engine.store.get_artifact(&summary.reference()).unwrap();
    assert_eq!(fetched.and_then(|row| row.revision), second_head);

    // Reassigned to another project, the commits still name the repository they are in.
    let submitted_in = cx.engine.store.get_task(&id).unwrap().unwrap().project;
    assert!(submitted_in.is_some());
    cx.engine
        .edit_task(
            &id,
            crate::TaskEdit {
                project: Some(Some("elsewhere".into())),
                ..Default::default()
            },
        )
        .unwrap();
    let moved = cx
        .engine
        .store
        .get_artifact(&summary.reference())
        .unwrap()
        .unwrap();
    assert_eq!(moved.revision_project, submitted_in);
}
