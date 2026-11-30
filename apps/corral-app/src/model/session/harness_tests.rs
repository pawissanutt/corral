//! An ACP agent's catalog in the `/` menu: what it may offer, which name wins a collision, and
//! the checks a chosen command passes again before it goes.

use corral_protocol::app::{ACP_SETTINGS_V1, ACP_WORKBENCH_V1};
use corral_protocol::detail::{
    CommandSource, DetailBody, DetailRef, SessionCommands, SlashCommand,
};
use corral_protocol::session_state::{Capability, SendPolicy, SessionState};
use serde_json::json;

use crate::model::Id;
use crate::model::daemon::{DetailCache, Feed, Link, detail_key};
use crate::model::effect::{Conn, Effect, Env};
use crate::model::nav::Form;
use crate::model::session::transcript::LiveSession;

use super::harness::{CORRAL, HARNESS};
use super::{Action, Cx, Facts, SessionRole, SlashMenu, State, Ui, actions, slash};

const SESSION: &str = "B-acp";

fn command(name: &str, source: CommandSource, hint: Option<&str>) -> SlashCommand {
    SlashCommand {
        name: name.into(),
        description: format!("{name} as the agent says"),
        source,
        args_hint: hint.map(str::to_owned),
    }
}

/// An idle ACP build whose host serves `compact` and `send`, its agent's catalog read, on a
/// connection with (`workbench`) or without the workbench.
fn served(workbench: bool) -> Feed {
    let mut feed = Feed {
        link: Link::Up,
        ..Feed::default()
    };
    feed.capabilities.insert(ACP_SETTINGS_V1.into());
    if workbench {
        feed.capabilities.insert(ACP_WORKBENCH_V1.into());
    }
    feed.assistants.insert(
        SESSION.into(),
        serde_json::from_value(json!({
            "id": SESSION, "kind": "build", "title": "Test", "state": "waiting",
            "live_in": "daemon", "pending": 0, "rev": 1
        }))
        .unwrap(),
    );
    let mut live = LiveSession {
        generation: Some(1),
        ..LiveSession::default()
    };
    live.replace_state(Some(Box::new(SessionState {
        can: ["acp_option", "send", "compact", "commands"]
            .into_iter()
            .map(|id| Capability {
                id: id.into(),
                unavailable: None,
            })
            .collect(),
        ..SessionState::default()
    })));
    feed.live.insert(Id::from(SESSION), live);
    let target = DetailRef::SessionCommands { id: SESSION.into() };
    let host = CommandSource::Host;
    feed.details.insert(
        detail_key(&target),
        DetailCache {
            transcript_seams: Default::default(),
            target,
            pages: Vec::new(),
            loading: false,
            stale: false,
            error: None,
            merged: Some(DetailBody::SessionCommands(SessionCommands {
                commands: vec![
                    command("compact", host, None),
                    command("review", host, Some("files to review")),
                    command("plan", host, None),
                    command("undo", host, None),
                    command("corral-export", host, None),
                    command("skill:lint", CommandSource::Skill, None),
                ],
            })),
        },
    );
    feed
}

fn menu(feed: &Feed, state: &State, draft: &str) -> Option<SlashMenu> {
    let id = Id::from(SESSION);
    let facts = Facts {
        role: SessionRole::Build,
        task: None,
    };
    let ui = Ui {
        draft: draft.into(),
        ..state.ui(SESSION).clone()
    };
    let env = Env {
        conn: Conn::Healthy,
        form: Form::Desktop,
    };
    let cx = Cx::new(feed, &ui, &id, env, &facts);
    slash(&cx, &actions(&cx))
}

fn harness_commands(menu: Option<SlashMenu>) -> Vec<String> {
    menu.into_iter()
        .flat_map(|menu| menu.rows)
        .filter(|row| row.source == Some(HARNESS))
        .map(|row| row.command)
        .collect()
}

/// Runs the highlighted row of the menu over `draft`, as Enter does.
fn choose(state: &mut State, feed: &Feed, draft: &str) -> Vec<Effect> {
    let id = Id::from(SESSION);
    state.act(
        Action::Draft {
            session: id,
            text: draft.into(),
        },
        feed,
    );
    let menu = menu(feed, state, draft).expect("the menu opens");
    let run = menu.rows[menu.at.expect("a row is highlighted")]
        .run
        .clone();
    run.into_iter()
        .flat_map(|action| state.act(action, feed))
        .collect()
}

fn sent(effects: &[Effect]) -> Vec<(String, SendPolicy)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SessionSend { send, .. } => Some((send.text.clone(), send.policy)),
            _ => None,
        })
        .collect()
}

/// The agent's catalog could have claimed Corral's names (`/plan`, `/corral-*`), offered the
/// history-changing `/undo` at one press, or listed a non-host source as the agent's own.
#[test]
fn the_agent_s_catalog_never_claims_corral_or_destructive_names() {
    let feed = served(true);
    let state = State::default();
    for typed in ["/plan", "/undo", "/corral-export", "/skill:lint", "/lint"] {
        assert!(
            harness_commands(menu(&feed, &state, typed)).is_empty(),
            "{typed} offered from the catalog"
        );
    }
    assert_eq!(harness_commands(menu(&feed, &state, "/rev")), ["/review"]);
    // Corral's own rows stay, marked apart from the agent's.
    let plan = menu(&feed, &state, "/corral-export").expect("Corral's export row");
    assert!(plan.rows.iter().all(|row| row.source == Some(CORRAL)));
}

/// An advertised `/compact` ran Corral's Compact action (which ACP refuses) instead of reaching
/// the agent, from the menu and typed with the menu closed alike.
#[test]
fn an_advertised_compact_goes_to_the_agent_as_typed() {
    let feed = served(true);
    let rows = menu(&feed, &State::default(), "/compact").expect("menu");
    let compact: Vec<_> = rows
        .rows
        .iter()
        .filter(|row| row.command == "/compact")
        .collect();
    assert_eq!(compact.len(), 1, "one row per name");
    assert_eq!(compact[0].source, Some(HARNESS));
    let mut state = State::default();
    let effects = choose(&mut state, &feed, "/compact");
    assert_eq!(sent(&effects), [("/compact".to_owned(), SendPolicy::Steer)]);
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::SessionAction { .. }))
    );
    let typed = state.act(
        Action::Send {
            session: Id::from(SESSION),
            text: "/compact keep the API notes".into(),
            policy: SendPolicy::Steer,
            attachments: Vec::new(),
            restore: None,
        },
        &feed,
    );
    assert_eq!(
        sent(&typed),
        [("/compact keep the API notes".to_owned(), SendPolicy::Steer)]
    );
}

/// A command chosen from a catalog that went stale, or from a session that restarted since the
/// menu was drawn, went out anyway and cleared the draft.
#[test]
fn a_stale_catalog_or_restarted_session_keeps_the_draft() {
    let draft = "/review src/lib.rs  tests";
    let fresh = served(true);
    let mut stale = fresh.clone();
    let target = detail_key(&DetailRef::SessionCommands { id: SESSION.into() });
    stale.details.get_mut(&target).unwrap().stale = true;
    // Drawn from the fresh catalog, run against the stale one.
    let mut state = State::default();
    state.act(
        Action::Draft {
            session: Id::from(SESSION),
            text: draft.into(),
        },
        &fresh,
    );
    let menu_rows = menu(&fresh, &state, draft).expect("menu");
    let run = menu_rows.rows[menu_rows.at.unwrap()].run.clone();
    for feed in [&stale, &{
        let mut restarted = fresh.clone();
        restarted.live.get_mut(SESSION).unwrap().generation = Some(2);
        restarted
    }] {
        let effects: Vec<Effect> = run
            .iter()
            .flat_map(|action| state.act(action.clone(), feed))
            .collect();
        assert!(sent(&effects).is_empty());
        assert_eq!(state.ui(SESSION).draft, draft);
    }
    let effects: Vec<Effect> = run
        .into_iter()
        .flat_map(|action| state.act(action, &fresh))
        .collect();
    assert_eq!(
        sent(&effects),
        [("/review src/lib.rs  tests".to_owned(), SendPolicy::Steer)]
    );
    assert!(state.ui(SESSION).draft.is_empty());
    // Chosen before any argument, a command that takes input fills the draft instead.
    let mut state = State::default();
    assert!(sent(&choose(&mut state, &fresh, "/rev")).is_empty());
    assert_eq!(state.ui(SESSION).draft, "/review ");
}

/// Without the workbench the connection never offered the agent's catalog, so nothing changes
/// for an old client: no harness rows and Corral's Compact keeps `/compact`.
#[test]
fn without_the_workbench_no_harness_command_is_offered() {
    let feed = served(false);
    let state = State::default();
    assert!(harness_commands(menu(&feed, &state, "/rev")).is_empty());
    let compact = menu(&feed, &state, "/compact").expect("Corral's Compact");
    assert!(
        compact
            .rows
            .iter()
            .all(|row| row.source.is_none() && row.id == "cmd-compact")
    );
}
