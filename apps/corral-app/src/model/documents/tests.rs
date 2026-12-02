use corral_types::{Document, DocumentFolder, DocumentTree};
use jiff::Timestamp;

use super::*;

fn folder(id: &str, parent: Option<&str>, name: &str) -> DocumentFolder {
    DocumentFolder {
        id: id.into(),
        project: "corral".into(),
        parent: parent.map(Into::into),
        name: name.into(),
        created: Timestamp::UNIX_EPOCH,
    }
}

fn document(id: &str, folder: Option<&str>, title: &str, kind: &str, about: &str) -> Document {
    Document {
        id: id.into(),
        project: "corral".into(),
        folder: folder.map(Into::into),
        title: title.into(),
        doc_type: kind.into(),
        description: Some(about.into()),
        created: Timestamp::UNIX_EPOCH,
        updated: Timestamp::UNIX_EPOCH,
        revision: 1,
        artifact: "corral:1".into(),
        withheld: false,
    }
}

fn library() -> DocumentTree {
    DocumentTree {
        project: "corral".into(),
        folders: vec![
            folder("F-1", None, "Architecture"),
            folder("F-2", Some("F-1"), "Decisions"),
        ],
        documents: vec![
            document(
                "D-1",
                Some("F-2"),
                "Socket only",
                "decision",
                "How the app reaches corrald",
            ),
            document("D-2", None, "Onboarding", "guide", "First steps for owners"),
        ],
    }
}

/// The search looked at titles alone: a document found only by its type, its description or
/// the folder it is in stayed hidden.
#[test]
fn search_finds_documents_by_type_description_and_folder() {
    let tree = library();
    let doc = |id: &str| Item::Document(id.into());
    assert!(tree::search(&tree, "decision").contains(&doc("D-1")));
    assert!(tree::search(&tree, "reaches CORRALD").contains(&doc("D-1")));
    assert!(tree::search(&tree, "architecture socket").contains(&doc("D-1")));
    assert_eq!(tree::search(&tree, "owners"), vec![doc("D-2")]);
    assert!(tree::search(&tree, "nothing-like-this").is_empty());
}

fn serve(feed: &mut crate::model::daemon::Feed, body: corral_protocol::detail::DetailBody) {
    let target = match &body {
        corral_protocol::detail::DetailBody::Document(detail) => {
            document_target("corral", &detail.document.id)
        }
        _ => tree_target("corral"),
    };
    feed.details.insert(
        crate::model::daemon::detail_key(&target),
        crate::model::daemon::DetailCache {
            transcript_seams: Default::default(),
            target,
            pages: Vec::new(),
            loading: false,
            stale: false,
            error: None,
            merged: Some(body),
        },
    );
}

/// An open document read its source from the tree row, and from a revision whose task moved to
/// another project: the page loaded and opened an artifact Documents may no longer show.
#[test]
fn an_open_document_never_reads_a_source_from_the_tree_or_a_withheld_revision() {
    use corral_protocol::detail::DetailBody;
    let mut feed = crate::model::preview::feed(0, String::new(), String::new(), None);
    feed.details.retain(|_, cache| {
        !matches!(
            cache.target,
            DetailRef::Documents { .. } | DetailRef::Document { .. }
        )
    });
    let tree = library();
    serve(&mut feed, DetailBody::Documents(tree.clone()));
    let state = State::at_document("corral", "D-2");
    let scope = crate::model::projects::Scope::Project(Id::from("corral"));
    let open = |feed: &crate::model::daemon::Feed| {
        page::page(&state, feed, &scope, crate::model::Form::Desktop)
            .document
            .expect("the document is open")
    };
    // Only the tree is served: its row names `corral:1`, which is not opened.
    assert_eq!(open(&feed).artifact, "");
    let mut document = tree.documents[1].clone();
    document.artifact.clear();
    document.withheld = true;
    let revision = corral_types::DocumentRevision {
        document: "D-2".into(),
        number: 1,
        artifact: String::new(),
        withheld: true,
        note: None,
        at: Timestamp::UNIX_EPOCH,
        by: corral_types::Actor::Owner,
        links: Default::default(),
        withheld_links: 1,
    };
    serve(
        &mut feed,
        DetailBody::Document(corral_types::DocumentDetail {
            document,
            path: Vec::new(),
            revisions: vec![revision],
        }),
    );
    let shown = open(&feed);
    assert_eq!(shown.artifact, "");
    assert!(matches!(
        shown.content.body,
        crate::model::artifacts::content::Body::Facts(_)
    ));
}

/// A held document detail kept opening a revision's source and links after a task change: an
/// older revision never opened before could fetch bytes that had since left the project.
#[test]
fn a_held_document_opens_no_source_or_link_until_corrald_reads_it_again() {
    use corral_protocol::detail::DetailBody;
    let mut feed = crate::model::preview::feed(0, String::new(), String::new(), None);
    feed.details.retain(|_, cache| {
        !matches!(
            cache.target,
            DetailRef::Documents { .. } | DetailRef::Document { .. }
        )
    });
    let tree = library();
    serve(&mut feed, DetailBody::Documents(tree.clone()));
    let mut document = tree.documents[1].clone();
    document.revision = 2;
    let revision = |number: u32| corral_types::DocumentRevision {
        document: "D-2".into(),
        number,
        artifact: format!("T-1:{number}"),
        withheld: false,
        note: None,
        at: Timestamp::UNIX_EPOCH,
        by: corral_types::Actor::Owner,
        links: corral_types::DocumentLinks {
            evidence: vec![format!("T-1:{number}")],
            ..Default::default()
        },
        withheld_links: 0,
    };
    serve(
        &mut feed,
        DetailBody::Document(corral_types::DocumentDetail {
            document,
            path: Vec::new(),
            revisions: vec![revision(2), revision(1)],
        }),
    );
    let mut state = State::at_document("corral", "D-2");
    state.act(Action::Revision(Some(1)));
    let scope = crate::model::projects::Scope::Project(Id::from("corral"));
    let open = |feed: &crate::model::daemon::Feed| {
        page::page(&state, feed, &scope, crate::model::Form::Desktop)
            .document
            .expect("the document is open")
    };
    let shown = open(&feed);
    assert_eq!(
        (shown.artifact.as_str(), shown.evidence.len()),
        ("T-1:1", 1)
    );
    // A task changed: the held detail is invalidated and read again before anything opens.
    let target = document_target("corral", "D-2");
    let invalidated = crate::model::daemon::detail_key(&target);
    for (stale, loading) in [(true, false), (true, true)] {
        if let Some(cache) = feed.details.get_mut(&invalidated) {
            cache.stale = stale;
            cache.loading = loading;
        }
        let shown = open(&feed);
        assert_eq!(shown.artifact, "");
        assert!(shown.evidence.is_empty() && shown.tasks.is_empty());
    }
}

#[test]
fn a_history_pin_never_falls_back_to_the_cached_head() {
    use corral_protocol::detail::DetailBody;
    let mut feed = crate::model::preview::feed(0, String::new(), String::new(), None);
    let load = |feed: &mut crate::model::daemon::Feed, head| {
        let mut document = document("D-2", None, "Onboarding", "guide", "First steps");
        document.revision = head;
        document.artifact = format!("corral:{head}");
        let revisions = (1..=head)
            .rev()
            .map(|number| corral_types::DocumentRevision {
                document: document.id.clone(),
                number,
                artifact: format!("corral:{number}"),
                withheld: false,
                note: None,
                at: Timestamp::UNIX_EPOCH,
                by: corral_types::Actor::Owner,
                links: Default::default(),
                withheld_links: 0,
            })
            .collect();
        serve(
            feed,
            DetailBody::Document(corral_types::DocumentDetail {
                document,
                revisions,
                path: Vec::new(),
            }),
        );
    };
    let route =
        crate::model::address::Place::parse("insight/documents/corral/D-2?revision=2").unwrap();
    let (scope, state) = launched(&route).unwrap();
    let open = |feed: &crate::model::daemon::Feed| {
        page::page(&state, feed, &scope, crate::model::Form::Desktop)
            .document
            .unwrap()
    };
    load(&mut feed, 1);
    let absent = open(&feed);
    assert_eq!(absent.revision, 2);
    assert!(absent.artifact.is_empty());
    assert!(matches!(absent.status, Status::Unavailable(_)));
    let key = crate::model::daemon::detail_key(&absent.target);
    feed.details.get_mut(&key).unwrap().loading = true;
    assert!(matches!(open(&feed).status, Status::Loading));
    for head in [2, 3] {
        load(&mut feed, head);
        let shown = open(&feed);
        assert_eq!(
            (shown.current, shown.revision, shown.artifact.as_str()),
            (head, 2, "corral:2")
        );
        assert_eq!(shown.link, format!("/{}", route.path()));
    }
}

/// A held detail that still looked current (no task change heard: a dropped task moving
/// projects) opened an older revision's source through the unscoped Artifact read, and its
/// links navigated straight from the held references.
#[test]
fn a_current_looking_detail_reads_and_opens_only_through_corralds_project_check() {
    use corral_protocol::detail::{DetailBody, DocumentOpened};
    let mut feed = crate::model::preview::feed(0, String::new(), String::new(), None);
    feed.details.retain(|_, cache| {
        !matches!(
            cache.target,
            DetailRef::Documents { .. } | DetailRef::Document { .. }
        )
    });
    let tree = library();
    serve(&mut feed, DetailBody::Documents(tree.clone()));
    let mut document = tree.documents[1].clone();
    document.revision = 2;
    let revision = |number: u32| corral_types::DocumentRevision {
        document: "D-2".into(),
        number,
        artifact: format!("T-1:{number}"),
        withheld: false,
        note: None,
        at: Timestamp::UNIX_EPOCH,
        by: corral_types::Actor::Owner,
        links: corral_types::DocumentLinks {
            evidence: vec![format!("T-1:{number}")],
            ..Default::default()
        },
        withheld_links: 0,
    };
    serve(
        &mut feed,
        DetailBody::Document(corral_types::DocumentDetail {
            document,
            path: Vec::new(),
            revisions: vec![revision(2), revision(1)],
        }),
    );
    let mut state = State::at_document("corral", "D-2");
    state.act(Action::Revision(Some(1)));
    let scope = crate::model::projects::Scope::Project(Id::from("corral"));
    let shown = page::page(&state, &feed, &scope, crate::model::Form::Desktop);
    // The never-opened revision's content is asked of the project-checked read only.
    let reads = page::reads(&shown);
    assert!(reads.contains(&DetailRef::DocumentSource {
        project: "corral".into(),
        id: "D-2".into(),
        revision: 1,
    }));
    assert!(!reads.iter().any(|read| matches!(
        read,
        DetailRef::Artifact { .. } | DetailRef::Citation { .. }
    )));
    // Pressing its evidence opens nothing until corrald answers this press's own check.
    state.act(Action::Check {
        revision: 1,
        go: open::Go::Artifact("T-1:1".into()),
    });
    let first = state.opening.clone().expect("a check waits").target;
    assert_eq!(open::checked(&state, &feed), None);
    let mut refused = feed.clone();
    refused.details.insert(
        crate::model::daemon::detail_key(&first),
        crate::model::daemon::DetailCache {
            transcript_seams: Default::default(),
            target: first.clone(),
            pages: Vec::new(),
            loading: false,
            stale: false,
            error: Some(crate::model::daemon::ClientError {
                code: "not_found".into(),
                message: "document link not found".into(),
            }),
            merged: None,
        },
    );
    assert!(matches!(open::checked(&state, &refused), Some(Err(_))));
    // An earlier allowed answer never stands in for a later press.
    let mut allowed = feed.clone();
    allowed.details.insert(
        crate::model::daemon::detail_key(&first),
        crate::model::daemon::DetailCache {
            transcript_seams: Default::default(),
            target: first.clone(),
            pages: Vec::new(),
            loading: false,
            stale: false,
            error: None,
            merged: Some(DetailBody::DocumentOpen(DocumentOpened {
                reference: "T-1:1".into(),
                // An older corrald returns no catalog row: the open goes by reference.
                artifact: None,
            })),
        },
    );
    assert_eq!(
        open::checked(&state, &allowed),
        Some(Ok(open::Go::Artifact("T-1:1".into())))
    );
    state.act(Action::Checked);
    state.act(Action::Check {
        revision: 1,
        go: open::Go::Artifact("T-1:1".into()),
    });
    assert_ne!(state.opening.as_ref().map(|o| &o.target), Some(&first));
    assert_eq!(open::checked(&state, &allowed), None);
    // Nor after the page's state is reset (another project and back, or a deep link): the
    // allowed reply stays in the feed, and the new press waits for its own.
    let mut followed = State::default();
    followed.act(Action::Follow("other".into()));
    followed.act(Action::Follow("corral".into()));
    followed.act(Action::Open(Some(Item::Document("D-2".into()))));
    for mut reset in [followed, State::at_document("corral", "D-2")] {
        reset.act(Action::Check {
            revision: 1,
            go: open::Go::Artifact("T-1:1".into()),
        });
        assert_ne!(reset.opening.as_ref().map(|o| &o.target), Some(&first));
        assert_eq!(open::checked(&reset, &allowed), None);
    }
}

/// Breadcrumbs named only the folder in view: a document two folders down lost the way back
/// to the folders above it.
#[test]
fn breadcrumbs_follow_the_parent_chain_down_to_the_document() {
    let tree = library();
    let names: Vec<String> = tree::chain(&tree, Some("F-2"))
        .iter()
        .map(|held| held.name.clone())
        .collect();
    assert_eq!(names, ["Architecture", "Decisions"]);
    let mut state = State::default();
    state.act(Action::Open(Some(Item::Document("D-1".into()))));
    assert_eq!(state.here(&tree).as_deref(), Some("F-2"));
    // Going up from the document lands on its folder, then that folder's parent, then the root.
    let up = state.key(&tree, "backspace");
    assert_eq!(
        up,
        Some(Action::Up {
            to: Some(Item::Folder("F-2".into())),
            from: Item::Document("D-1".into())
        })
    );
    state.act(Action::Open(Some(Item::Folder("F-2".into()))));
    let Some(Action::Up { to, .. }) = state.key(&tree, "left") else {
        panic!("left goes up a folder");
    };
    assert_eq!(to, Some(Item::Folder("F-1".into())));
}

/// Adding an artifact from its preview publishes exactly that reference in its own project at
/// the chosen folder, and only that form returns to Artifacts on Cancel.
#[test]
fn an_added_artifact_publishes_its_exact_reference_and_only_its_form_returns() {
    use crate::model::projects::Scope;
    use corral_types::{DocumentOp, Op};

    let adding = Adding {
        project: "corral".into(),
        reference: "corral:2".into(),
        title: "Submit to land".into(),
        doc_type: "report".into(),
        description: None,
    };
    let back = Back {
        reference: "corral:2".into(),
        scope: Scope::All,
        selected: None,
        full: Some("corral:2".into()),
    };
    let mut state = State::adding(&adding, back, 4);
    assert_eq!(state.opened, 5);
    assert!(
        !state
            .draft
            .as_ref()
            .unwrap()
            .fields()
            .contains(&Field::Artifact)
    );
    state.act(Action::Edit(Field::Title, "Landing flow".into()));
    state.act(Action::Place(Some("F-1".into())));
    let Op::Document(DocumentOp::Publish {
        project,
        folder,
        title,
        doc_type,
        artifact,
        ..
    }) = state.draft.as_ref().unwrap().op("corral")
    else {
        panic!("an added artifact publishes");
    };
    assert_eq!(
        (
            project.as_str(),
            folder.as_deref(),
            title.as_str(),
            doc_type.as_str(),
            artifact.as_str()
        ),
        ("corral", Some("F-1"), "Landing flow", "report", "corral:2")
    );
    assert_eq!(
        state.back.as_ref().map(|back| &back.scope),
        Some(&Scope::All)
    );
    state.act(Action::Form(Some(Draft::new(FormKind::NewFolder, None))));
    assert_eq!(state.back, None);
}

#[test]
fn tree_rows_reflect_hierarchy_and_collapse_in_place() {
    let tree = library();
    let mut state = State::default();

    let all: Vec<_> = state
        .visible_nodes(&tree)
        .into_iter()
        .map(|n| (n.item, n.depth, n.expanded))
        .collect();
    assert_eq!(
        all,
        vec![
            (Item::Folder("F-1".into()), 0, true),
            (Item::Folder("F-2".into()), 1, true),
            (Item::Document("D-1".into()), 2, false),
            (Item::Document("D-2".into()), 0, false),
        ]
    );

    // Collapsing F-1 hides F-2 and D-1 while keeping root document D-2 visible.
    state.act(Action::Toggle("F-1".into()));
    let folded: Vec<_> = state
        .visible_nodes(&tree)
        .into_iter()
        .map(|n| (n.item, n.depth, n.expanded))
        .collect();
    assert_eq!(
        folded,
        vec![
            (Item::Folder("F-1".into()), 0, false),
            (Item::Document("D-2".into()), 0, false),
        ]
    );

    // Toggling F-1 again restores the full subtree.
    state.act(Action::Toggle("F-1".into()));
    assert_eq!(state.visible_nodes(&tree).len(), 4);
}
