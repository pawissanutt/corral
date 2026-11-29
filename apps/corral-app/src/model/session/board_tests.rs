use corral_protocol::detail::{
    BoardPlan, BoardTask, BoardTaskPlan, BuildBoard, BuildPlanTaskPage, DetailBody, DetailRef,
    DetailReply,
};
use corral_protocol::session_state::{BoardBrief, Capability, SessionState};

use super::transcript::LiveSession;
use super::{Cx, Facts, SessionRole, Ui, board_tab};
use crate::model::Id;
use crate::model::daemon::{ClientError, DetailCache, Feed, detail_key};
use crate::model::health::daemon_env;
use crate::model::hue::Hue;
use crate::model::nav::Form;

const SESSION: &str = "B-k3x9";

/// A build whose host serves the board, with its state's board brief, and the board as read.
fn feed(brief: Option<BoardBrief>, tasks: Vec<BoardTask>) -> Feed {
    let mut feed = Feed::default();
    let mut live = LiveSession::default();
    live.replace_state(Some(Box::new(SessionState {
        can: vec![Capability {
            id: "board".into(),
            unavailable: None,
        }],
        board: brief,
        ..SessionState::default()
    })));
    feed.live.insert(Id::from(SESSION), live);
    let target = DetailRef::BuildBoard { id: SESSION.into() };
    let body = DetailBody::BuildBoard(BuildBoard {
        tasks,
        proposed: None,
        unavailable: None,
        routing_labels: None,
        routing_omitted: false,
    });
    feed.details.insert(
        detail_key(&target),
        DetailCache {
            transcript_seams: Default::default(),
            target,
            pages: vec![DetailReply {
                etag: "e1".into(),
                as_of: "2026-11-19T12:00:00Z".into(),
                seq: 1,
                next: None,
                body: Some(body.clone()),
            }],
            loading: false,
            stale: false,
            error: None,
            merged: Some(body),
        },
    );
    feed
}

const CLIPPED: &str = "Move the token store behind a trait.";
const WHOLE: &str = "Move the token store behind a trait.\n\nAcceptance: every caller compiles against the trait, and the old module is gone.";

/// A build proposing one task whose brief the board reply clipped, with that brief open on this
/// device and its read in `brief`: the whole brief, or the read's failure.
fn brief_tab(brief: Result<&str, &str>) -> super::PlanTask {
    let mut feed = feed(None, Vec::new());
    let board = DetailRef::BuildBoard { id: SESSION.into() };
    let proposed = DetailBody::BuildBoard(BuildBoard {
        tasks: Vec::new(),
        proposed: Some(BoardPlan {
            title: "Split auth".into(),
            project: None,
            why: "Two services.".into(),
            tasks: vec![BoardTaskPlan {
                key: "t1".into(),
                project: None,
                title: "Token store".into(),
                kind: None,
                size: None,
                difficulty: None,
                tags: Vec::new(),
                profile: None,
                depends: Vec::new(),
                body: CLIPPED.into(),
                body_bytes: WHOLE.len() as u64,
                route: None,
            }],
        }),
        unavailable: None,
        routing_labels: None,
        routing_omitted: false,
    });
    if let Some(cache) = feed.details.get_mut(&detail_key(&board)) {
        cache.merged = Some(proposed);
    }
    let target = DetailRef::BuildPlanTask {
        id: SESSION.into(),
        key: "t1".into(),
    };
    let (merged, error) = match brief {
        Ok(text) => (
            Some(DetailBody::BuildPlanTask(BuildPlanTaskPage {
                key: "t1".into(),
                body: text.into(),
                bytes: text.len() as u64,
                offset: 0,
            })),
            None,
        ),
        Err(code) => (
            None,
            Some(ClientError {
                code: code.into(),
                message: "no proposed board task has this key".into(),
            }),
        ),
    };
    feed.details.insert(
        detail_key(&target),
        DetailCache {
            transcript_seams: Default::default(),
            target,
            pages: Vec::new(),
            loading: false,
            stale: false,
            error,
            merged,
        },
    );
    let id = Id::from(SESSION);
    let facts = Facts {
        role: SessionRole::Build,
        task: None,
    };
    let mut ui = Ui::default();
    ui.board.opened.insert("t1".into());
    let cx = Cx::new(&feed, &ui, &id, daemon_env(&feed, Form::Desktop), &facts);
    let tab = board_tab(&cx);
    tab.plan
        .and_then(|plan| plan.tasks.into_iter().next())
        .expect("the proposed task is shown")
}

/// A clipped brief is replaced by the whole brief once read, and stays clipped with its reason
/// (and a way to read it again) when the read fails, instead of showing nothing or pretending
/// the clipped text is all of it.
#[test]
fn a_clipped_brief_is_replaced_by_the_whole_brief_once_read_and_stays_clipped_when_the_read_fails()
{
    let read = brief_tab(Ok(WHOLE));
    assert_eq!(read.body.as_deref(), Some(WHOLE));
    assert!(read.read.is_none());
    assert!(read.more.is_none());

    let failed = brief_tab(Err("not_found"));
    assert_eq!(failed.body.as_deref(), Some(CLIPPED));
    let why = failed.read.expect("the failed read is said");
    assert_eq!(why.hue, Hue::Fail);
    assert!(why.retry.is_some());
}

fn proposed_task(key: &str, project: Option<&str>, depends: &[&str]) -> BoardTaskPlan {
    BoardTaskPlan {
        key: key.into(),
        project: project.map(str::to_owned),
        title: key.into(),
        kind: None,
        size: None,
        difficulty: None,
        tags: Vec::new(),
        profile: None,
        depends: depends.iter().map(|key| (*key).to_owned()).collect(),
        body: String::new(),
        body_bytes: 0,
        route: None,
    }
}

/// A task without its own project is filed in the plan's, and the plan names every project it
/// files in; a filed task shows the key and project the board confirmed, an older one neither.
#[test]
fn a_plan_names_each_tasks_effective_project_and_a_filed_task_its_confirmed_identity() {
    let named = |id: &str, key: Option<&str>, project: Option<&str>| BoardTask {
        id: id.into(),
        key: key.map(str::to_owned),
        project: project.map(str::to_owned),
        title: id.into(),
        status: "backlog".into(),
        phase: "backlog".into(),
        size: None,
        difficulty: None,
        tags: Vec::new(),
        depends: Vec::new(),
        detail: None,
        updated_at: "2026-11-19T12:00:00Z".into(),
    };
    let mut feed = feed(None, Vec::new());
    let target = DetailRef::BuildBoard { id: SESSION.into() };
    let body = DetailBody::BuildBoard(BuildBoard {
        tasks: vec![
            named("T-7", Some("publish"), Some("site")),
            named("T-6", None, None),
        ],
        proposed: Some(BoardPlan {
            title: "Split".into(),
            project: Some("corral".into()),
            why: String::new(),
            tasks: vec![
                proposed_task("a", None, &[]),
                proposed_task("b", Some("site"), &["a"]),
            ],
        }),
        unavailable: None,
        routing_labels: None,
        routing_omitted: false,
    });
    if let Some(cache) = feed.details.get_mut(&detail_key(&target)) {
        cache.merged = Some(body);
    }
    let id = Id::from(SESSION);
    let facts = Facts {
        role: SessionRole::Build,
        task: None,
    };
    let ui = Ui::default();
    let cx = Cx::new(&feed, &ui, &id, daemon_env(&feed, Form::Desktop), &facts);
    let tab = board_tab(&cx);

    let plan = tab.plan.expect("the plan is shown");
    assert_eq!(plan.facts, "for corral, site · 2 tasks · 1 dependency");
    assert!(
        plan.tasks[0]
            .facts
            .as_deref()
            .is_some_and(|f| f.starts_with("project corral"))
    );
    assert!(
        plan.tasks[1]
            .facts
            .as_deref()
            .is_some_and(|f| f.starts_with("project site"))
    );
    assert_eq!(plan.tasks[1].depends.as_deref(), Some("after a"));
    assert!(tab.rows[0].meta.starts_with("publish → site → T-7 · "));
    assert!(tab.rows[1].meta.starts_with("size "));
}

/// The plan card dropped the engine's route: each proposed task shows the prediction corrald
/// attached (resolved or blocked, its reason as served), the menu shows once on the card, and an
/// older daemon's task without a route shows none.
#[test]
fn a_served_route_and_routing_menu_reach_the_plan_card_and_an_absent_route_shows_none() {
    use corral_types::{RoutingMenuEntry, WorkerRoutePreview};
    let mut feed = feed(None, Vec::new());
    let target = DetailRef::BuildBoard { id: SESSION.into() };
    let mut resolved = proposed_task("docs", None, &[]);
    resolved.route = Some(WorkerRoutePreview::Resolved {
        profile: "omp".into(),
        label: Some("writing".into()),
        reason: "routing[2] matched label writing".into(),
    });
    let mut blocked = proposed_task("ui", None, &[]);
    blocked.route = Some(WorkerRoutePreview::Blocked {
        reason: "no routing rule matches and no default profile is set".into(),
    });
    let body = DetailBody::BuildBoard(BuildBoard {
        tasks: Vec::new(),
        proposed: Some(BoardPlan {
            title: "Split".into(),
            project: None,
            why: String::new(),
            tasks: vec![resolved, blocked, proposed_task("old", None, &[])],
        }),
        unavailable: None,
        routing_labels: Some(vec![RoutingMenuEntry {
            label: "writing".into(),
            description: "The deliverable is prose".into(),
            aliases: vec!["docs".into()],
        }]),
        routing_omitted: true,
    });
    if let Some(cache) = feed.details.get_mut(&detail_key(&target)) {
        cache.merged = Some(body);
    }
    let id = Id::from(SESSION);
    let facts = Facts {
        role: SessionRole::Build,
        task: None,
    };
    let ui = Ui::default();
    let cx = Cx::new(&feed, &ui, &id, daemon_env(&feed, Form::Desktop), &facts);
    let plan = board_tab(&cx).plan.expect("the plan is shown");

    let resolved = plan.tasks[0].route.as_ref().expect("the resolved route");
    assert!(resolved.words.contains("omp"));
    assert!(resolved.words.contains("routing[2] matched label writing"));
    let blocked = plan.tasks[1].route.as_ref().expect("the blocked route");
    assert!(
        blocked
            .words
            .contains("no routing rule matches and no default profile is set")
    );
    assert_ne!(blocked.hue, resolved.hue);
    assert_eq!(plan.tasks[2].route, None);
    let labels = plan.labels.expect("the menu");
    assert_eq!(labels.len(), 1);
    assert!(labels[0].contains("writing") && labels[0].contains("The deliverable is prose"));
}
