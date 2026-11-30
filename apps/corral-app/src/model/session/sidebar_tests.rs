use corral_protocol::app::ACP_WORKBENCH_V1;
use corral_protocol::detail::{
    ChangesComparison, DetailBody, DetailRef, DetailReply, SessionChanges,
};
use corral_protocol::session_state::{AcpObservation, Capability, SessionState, UsageBrief};
use serde_json::json;

use super::{Action, Cx, DetailKind, Facts, SessionRole, SidebarAction, State, Ui, details};
use crate::model::Id;
use crate::model::daemon::{DetailCache, Feed, detail_key};
use crate::model::health::daemon_env;
use crate::model::nav::Form;
use crate::model::session::transcript::LiveSession;

const SESSION: &str = "B-k3x9";

/// A build whose host serves `can`.
fn feed(can: &[&str]) -> Feed {
    let mut feed = Feed::default();
    let mut session = LiveSession::default();
    session.replace_state(Some(Box::new(SessionState {
        can: can
            .iter()
            .map(|id| Capability {
                id: (*id).into(),
                unavailable: None,
            })
            .collect(),
        ..SessionState::default()
    })));
    feed.live.insert(Id::from(SESSION), session);
    feed
}

fn shown(feed: &Feed, state: &State) -> Option<(bool, Vec<DetailKind>)> {
    let id = Id::from(SESSION);
    let facts = Facts {
        role: SessionRole::Build,
        task: None,
    };
    let ui = Ui::default();
    let cx = Cx::new(feed, &ui, &id, daemon_env(feed, Form::Desktop), &facts);
    details(&cx, &state.panel).map(|details| {
        (
            details.shown,
            details
                .sections
                .iter()
                .map(|section| section.section)
                .collect(),
        )
    })
}

/// Details opens by default only where it fits beside the conversation, and once the owner
/// closed it a wide page does not open it again; a section the host declared it does not serve
/// is not listed, a board the host serves is.
#[test]
fn details_follow_the_width_until_the_owner_chooses() {
    let mut state = State::default();
    let served = feed(&["changes", "children", "plan", "context", "board"]);
    let bare = feed(&["changes", "children"]);
    let (open, sections) = shown(&served, &state).expect("a build has Details");
    assert!(!open, "closed while the page is narrow");
    assert_eq!(
        sections,
        [
            DetailKind::Changes,
            DetailKind::Agents,
            DetailKind::Plan,
            DetailKind::Usage,
            DetailKind::Context,
            DetailKind::Board
        ]
    );
    assert_eq!(
        shown(&bare, &state).map(|(_, sections)| sections),
        Some(vec![
            DetailKind::Changes,
            DetailKind::Agents,
            DetailKind::Usage
        ])
    );

    state.act(Action::Sidebar(SidebarAction::Wide(true)), &served);
    assert_eq!(shown(&served, &state).map(|(open, _)| open), Some(true));
    state.act(Action::Sidebar(SidebarAction::Toggle), &served);
    assert_eq!(shown(&served, &state).map(|(open, _)| open), Some(false));
    state.act(Action::Sidebar(SidebarAction::Wide(false)), &served);
    state.act(Action::Sidebar(SidebarAction::Wide(true)), &served);
    assert_eq!(shown(&served, &state).map(|(open, _)| open), Some(false));
}

/// Every Details section starts folded to prevent information overload; Usage and Board have no
/// dead fold caret, Plan carries its open-ledger action, and toggling unfolds only the chosen
/// section.
#[test]
fn details_sections_start_folded_and_only_foldable_sections_toggle() {
    let mut state = State::default();
    let served = feed(&["changes", "children", "plan", "context", "board"]);
    let id = Id::from(SESSION);
    let facts = Facts {
        role: SessionRole::Build,
        task: None,
    };
    let ui = Ui::default();
    let cx = Cx::new(
        &served,
        &ui,
        &id,
        daemon_env(&served, Form::Desktop),
        &facts,
    );

    let initial = details(&cx, &state.panel).expect("details");
    assert!(initial.sections.iter().all(|s| s.folded));
    assert!(
        initial
            .sections
            .iter()
            .find(|s| s.section == DetailKind::Usage)
            .is_some_and(|s| !s.foldable && s.view.is_some())
    );
    assert!(
        initial
            .sections
            .iter()
            .find(|s| s.section == DetailKind::Plan)
            .is_some_and(|s| s.foldable && s.view.is_some())
    );

    state.act(
        Action::Sidebar(SidebarAction::Fold(DetailKind::Plan)),
        &served,
    );
    let after = details(&cx, &state.panel).expect("details");
    assert!(
        after
            .sections
            .iter()
            .find(|s| s.section == DetailKind::Plan)
            .is_some_and(|s| !s.folded && s.content.is_some())
    );
    assert!(
        after
            .sections
            .iter()
            .find(|s| s.section == DetailKind::Context)
            .is_some_and(|s| s.folded)
    );
}

/// An attended ACP build whose host declares the workbench parts and reports `observation`,
/// on a connection with or without `acp.workbench.v1`.
fn acp(workbench: bool, observation: Option<AcpObservation>) -> Feed {
    let mut feed = feed(&["acp_option", "changes", "plan", "questions"]);
    let live = feed.live.get_mut(SESSION).unwrap();
    let mut state = live.state.clone().unwrap();
    state.acp_observation = observation;
    state.usage = UsageBrief {
        reported: Some(false),
        ..UsageBrief::default()
    };
    live.replace_state(Some(Box::new(state)));
    feed.link = crate::model::daemon::Link::Up;
    if workbench {
        feed.capabilities.insert(ACP_WORKBENCH_V1.into());
    }
    feed
}

fn observation() -> AcpObservation {
    AcpObservation {
        title: Some("Fix the flaky login test".into()),
        context_used: Some(80),
        context_size: Some(100),
        cost_amount: Some(0.12),
        cost_currency: Some("USD".into()),
    }
}

fn page_of(feed: &Feed, state: &State) -> super::SessionPage {
    let env = daemon_env(feed, Form::Desktop);
    super::page(feed, state, &Id::from(SESSION), env)
}

fn hold(feed: &mut Feed, target: DetailRef, body: DetailBody) {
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
}

/// The harness's title, context and cost show as the harness's, beside the owner's name and the
/// unreported usage, never as billable usage; absent or invalid fields, and a connection without
/// the workbench, show none of them.
#[test]
fn harness_observation_is_shown_as_the_harness_s_and_never_as_usage() {
    let state = State::default();
    let page = page_of(&acp(true, Some(observation())), &state);
    let titled = page
        .header
        .meta
        .iter()
        .find(|meta| meta.label == Some("harness title"))
        .expect("the harness title is in the meta line");
    assert!(titled.value.contains("Fix the flaky login test"));
    assert_ne!(page.header.name, titled.value);
    assert!(page.status.meter.full.contains("80 / 100"));
    assert!(page.status.meter.full.contains("harness"));
    assert_eq!(page.status.cost.text, "$–");
    let usage = page
        .details
        .unwrap()
        .sections
        .into_iter()
        .find(|section| section.section == DetailKind::Usage)
        .unwrap();
    assert!(usage.body.summary.contains("cost 0.12 USD"));
    assert!(usage.body.summary.contains("harness-reported"));

    let invalid = AcpObservation {
        title: Some("bad\u{7}".into()),
        context_used: Some(80),
        context_size: None,
        cost_amount: Some(0.12),
        cost_currency: None,
    };
    for feed in [
        acp(true, None),
        acp(true, Some(invalid)),
        acp(false, Some(observation())),
    ] {
        let page = page_of(&feed, &state);
        assert!(
            page.header
                .meta
                .iter()
                .all(|meta| meta.label != Some("harness title"))
        );
        assert_eq!(page.status.meter.full, "ctx –");
        let details = page.details.unwrap();
        let usage = details
            .sections
            .iter()
            .find(|section| section.section == DetailKind::Usage)
            .unwrap();
        assert!(!usage.body.summary.contains("harness"));
    }
}

/// The Plan section's summary: a workbench harness plan hides Corral's internal update counter,
/// a Pi plan still shows its revision.
#[test]
fn harness_plan_summary_hides_the_internal_revision_and_pi_keeps_it() {
    let plan = || {
        DetailBody::SessionPlan(
            serde_json::from_value(json!({
                "plan": {
                    "title": "auth", "revision": 7,
                    "steps": [
                        {"id": "s1", "text": "Split", "state": "done"},
                        {"id": "s2", "text": "Test", "state": "pending"}
                    ]
                },
                "stale": false, "history": []
            }))
            .unwrap(),
        )
    };
    let target = DetailRef::SessionPlan { id: SESSION.into() };
    let summary = |feed: &Feed| {
        page_of(feed, &State::default())
            .details
            .unwrap()
            .sections
            .into_iter()
            .find(|section| section.section == DetailKind::Plan)
            .unwrap()
            .body
            .summary
    };

    let mut harness = acp(true, None);
    hold(&mut harness, target.clone(), plan());
    let said = summary(&harness);
    assert!(said.contains("auth") && said.contains("1/2"), "{said}");
    assert!(!said.contains("· r"), "{said}");

    let mut pi = feed(&["changes", "children", "plan", "context", "board"]);
    hold(&mut pi, target, plan());
    let said = summary(&pi);
    assert!(said.contains("auth · r7 · 1/2"), "{said}");
}

/// A workbench ACP session's changes are its checkout's and its plan is the harness's,
/// read-only, with no Pi plan commands; without the workbench neither shows.
#[test]
fn acp_checkout_changes_and_harness_plan_are_labelled_and_need_the_workbench() {
    let mut feed = acp(true, None);
    let mut state = State::default();
    let page = page_of(&feed, &state);
    let labels: Vec<&str> = page
        .details
        .as_ref()
        .unwrap()
        .sections
        .iter()
        .map(|section| section.label)
        .collect();
    assert!(labels.contains(&"Checkout changes"));
    assert!(labels.contains(&"Harness plan"));
    assert!(page.tabs.iter().any(|tab| tab.label == "Checkout changes"));

    let changes = DetailRef::SessionChanges {
        id: SESSION.into(),
        comparison: ChangesComparison::Session,
        scope: None,
    };
    let clean: SessionChanges = serde_json::from_value(json!({
        "comparison": "session", "root": "/repo", "base": "aece0a19", "head": "aece0a19",
        "total": 0, "added": 0, "removed": 0, "truncated": false
    }))
    .unwrap();
    hold(
        &mut feed,
        changes.clone(),
        DetailBody::SessionChanges(clean),
    );
    let id = Id::from(SESSION);
    let facts = Facts {
        role: SessionRole::Build,
        task: None,
    };
    let ui = Ui::default();
    let cx = Cx::new(&feed, &ui, &id, daemon_env(&feed, Form::Desktop), &facts);
    let tab = super::changes_tab(&cx);
    assert!(
        tab.comparison
            .unwrap()
            .label
            .starts_with("Checkout changes")
    );
    assert!(tab.empty.unwrap().contains("clean"));
    let unknown: SessionChanges = serde_json::from_value(json!({
        "comparison": "session", "root": "/repo", "total": 0, "added": 0, "removed": 0,
        "truncated": false, "error": "The recorded comparison base no longer exists"
    }))
    .unwrap();
    hold(&mut feed, changes, DetailBody::SessionChanges(unknown));
    let cx = Cx::new(&feed, &ui, &id, daemon_env(&feed, Form::Desktop), &facts);
    let tab = super::changes_tab(&cx);
    assert!(tab.error.unwrap().contains("unavailable"));
    assert!(tab.empty.is_none());

    state.act(
        Action::Sidebar(SidebarAction::Plan(super::plan::PlanAction::Open {
            session: id.clone(),
            step: None,
        })),
        &feed,
    );
    let cx = Cx::new(
        &feed,
        state.ui(SESSION),
        &id,
        daemon_env(&feed, Form::Desktop),
        &facts,
    );
    let ledger = super::plan::ledger(&cx).unwrap();
    assert_eq!(ledger.title, "Harness plan");
    assert!(ledger.history.is_empty() && ledger.history_empty.is_none());
    let rows = super::plan::actions(&cx).unwrap().rows;
    assert!(rows.iter().all(|row| row.command.is_none()));

    let old = acp(false, None);
    let page = page_of(&old, &State::default());
    let kinds: Vec<DetailKind> = page
        .details
        .map(|details| details.sections.iter().map(|s| s.section).collect())
        .unwrap_or_default();
    assert!(!kinds.contains(&DetailKind::Changes) && !kinds.contains(&DetailKind::Plan));
    assert!(page.tabs.iter().all(|tab| tab.tab != super::Tab::Changes));
}
