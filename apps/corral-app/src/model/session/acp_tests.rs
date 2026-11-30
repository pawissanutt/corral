use corral_protocol::acp::{AcpPermission, SessionAcpOption};
use corral_protocol::app::ACP_SETTINGS_V1;
use corral_protocol::detail::CardKind;
use corral_protocol::session_state::{Capability, SessionState};
use serde_json::json;

use crate::model::Id;
use crate::model::daemon::{Feed, Link};
use crate::model::effect::{Conn, Effect, Env};
use crate::model::nav::Form;

use super::questions_tests::{SESSION, answers, card, feed_with, option, question};
use super::{Action, DockAction, State};

const ID: &str = "permission-generation-1";

fn ready(feed: &mut Feed) {
    feed.link = Link::Up;
    feed.capabilities.insert(ACP_SETTINGS_V1.into());
    feed.assistants.insert(SESSION.into(), serde_json::from_value(json!({
        "id": SESSION, "kind": "build", "title": "Test", "state": "waiting", "live_in": "daemon",
        "pending": 0, "rev": 1
    })).unwrap());
}

fn permission(truncated: bool) -> Feed {
    let allow = corral_protocol::acp::AcpPermissionChoice::AllowOnce;
    let deny = corral_protocol::acp::AcpPermissionChoice::Deny;
    let opts = [allow, deny].map(|choice| {
        let mut rendered = option(choice.id());
        rendered.label = choice.label().into();
        rendered
    });
    let mut card = card(
        ID,
        CardKind::Permission,
        vec![question(opts.to_vec(), false)],
    );
    card.permission = Some(AcpPermission {
        harness: "Test harness".into(),
        action: Some("Read file".into()),
        command: Some("read <file>\n\x1b[2J".into()),
        cwd: None,
        paths: vec!["a[1].txt".into()],
    });
    card.body_more = truncated;
    let mut feed = feed_with(
        card,
        SessionState {
            open: true,
            can: vec![Capability {
                id: "cards".into(),
                unavailable: None,
            }],
            ..Default::default()
        },
    );
    ready(&mut feed);
    feed
}

#[test]
fn acp_permission_details_match_across_forms_and_only_exact_live_answers_send() {
    let session = Id::from(SESSION);
    let mut feed = permission(false);
    let mut state = State::default();
    let bring = Action::Dock(DockAction::Bring {
        session: session.clone(),
        card: ID.into(),
    });
    assert!(state.act(bring.clone(), &feed).is_empty());

    let mut cards = [Form::Terminal, Form::Desktop, Form::Phone]
        .into_iter()
        .map(|form| {
            super::page(
                &feed,
                &state,
                &session,
                Env {
                    conn: Conn::Healthy,
                    form,
                },
            )
            .dock
            .choice
            .unwrap()
        });
    let terminal = cards.next().unwrap();
    assert!(cards.all(|other| other == terminal));
    let body = terminal.body.unwrap();
    assert!(body.contains("Working directory: unknown"));
    assert!(body.contains("Affected paths: \"a[1].txt\""));
    assert!(body.contains("read <file>\\n\\u{1b}[2J"));
    assert!(terminal.own.is_none());
    assert!(terminal.hint.is_empty());
    let allow = terminal.options[0].action.clone().unwrap();
    let deny = terminal.options[1].action.clone().unwrap();
    assert!(state.act(terminal.not_now, &feed).is_empty());
    assert!(state.act(allow.clone(), &feed).is_empty());
    state.act(bring.clone(), &feed);
    assert!(
        state
            .act(
                Action::Dock(DockAction::Choose {
                    session: session.clone(),
                    card: ID.into(),
                    option: "allow_once".into(),
                }),
                &feed
            )
            .is_empty()
    );
    let mut grant_device = State::default();
    grant_device.act(bring, &feed);
    let sent = answers(&grant_device.act(allow.clone(), &feed));
    assert_eq!(sent[0].answers[0].options, ["allow_once"]);
    assert!(sent[0].answers[0].text.is_none());

    assert!(state.act(allow.clone(), &permission(true)).is_empty());
    feed.live.get_mut(SESSION).unwrap().reset();
    assert!(state.act(allow.clone(), &feed).is_empty());
    feed = permission(false);
    let sent = answers(&state.act(deny, &feed));
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].card, ID);
    assert_eq!(sent[0].answers[0].options, ["deny"]);
    assert!(sent[0].answers[0].text.is_none());
    assert!(!sent[0].dismiss);
    assert!(sent[0].expected_model.is_none());
    assert!(state.act(allow.clone(), &feed).is_empty());

    let live = feed.live.get_mut(SESSION).unwrap().state.as_mut().unwrap();
    live.cards.clear();
    live.acp_permission_receipts.push(serde_json::from_value(json!({
        "card_id": ID, "turn": 1, "timestamp": "2026-11-19T12:00:00Z", "decision": "denied", "reason": "owner"
    })).unwrap());
    let mut other_device = State::default();
    assert!(other_device.act(allow, &feed).is_empty());
    let dock = super::questions_tests::dock_of(&feed, &other_device);
    assert!(dock.choice.is_none());
    assert!(
        dock.permission_receipt
            .unwrap()
            .contains("Denied (owner decision)")
    );
}

#[test]
fn acp_option_requires_idle_unique_catalog_and_exact_expected_value() {
    let mut feed = permission(false);
    let live = feed.live.get_mut(SESSION).unwrap().state.as_mut().unwrap();
    live.cards.clear();
    live.can = vec![Capability {
        id: "acp_option".into(),
        unavailable: None,
    }];
    live.acp = Some(serde_json::from_value(json!({
        "requested": { "mode": "default-id" },
        "options": [{"id":"m1", "name":"Permission mode", "category":"mode", "current_value":"default-id", "values":[
            {"id":"default-id", "name":"Default"}, {"id":"v2", "name":"Review"}
        ]}]
    })).unwrap());
    let request = SessionAcpOption {
        id: SESSION.into(),
        config_id: "m1".into(),
        value: "v2".into(),
        expected_value: "default-id".into(),
    };
    let choose = |request, seen_seq| Action::AcpOption {
        request,
        generation: None,
        seen_seq,
    };
    let mut state = State::default();
    let shown = |feed: &Feed, state: &State| {
        super::page(
            feed,
            state,
            &Id::from(SESSION),
            Env {
                conn: Conn::Healthy,
                form: Form::Desktop,
            },
        )
    };
    let busy = shown(&feed, &state).details.unwrap().acp.unwrap();
    assert!(busy.status.contains("must be idle"));
    assert!(busy.options[0].values[1].action.is_none());
    assert!(state.act(choose(request.clone(), None), &feed).is_empty());
    feed.live
        .get_mut(SESSION)
        .unwrap()
        .state
        .as_mut()
        .unwrap()
        .open = false;
    assert!(
        state
            .act(
                choose(
                    SessionAcpOption {
                        expected_value: "old-value".into(),
                        ..request.clone()
                    },
                    None
                ),
                &feed
            )
            .is_empty()
    );
    assert!(
        state
            .act(choose(request.clone(), Some(9)), &feed)
            .is_empty()
    );
    let page = shown(&feed, &state);
    let summary = page.header.acp_mode.clone().unwrap();
    assert!(summary.contains("Mode Default"), "{summary}");
    let acp = page.details.unwrap().acp.unwrap();
    assert!(!acp.locked);
    assert_eq!(acp.options[0].label, "Permission mode");
    assert_eq!(acp.options[0].raw_id, "m1");
    assert_eq!(acp.options[0].current, "Default");
    assert_eq!(acp.options[0].current_id, "default-id");
    assert_eq!(acp.options[0].startup_diff, None);
    assert!(acp.mode.contains("chosen: \"Default\" (\"default-id\")"));
    assert!(acp.mode.contains("effective: \"Default\" (\"default-id\")"));
    let action = acp.options[0].values[1].action.clone().unwrap();
    assert!(
        matches!(state.act(action.clone(), &feed).as_slice(), [Effect::SessionAcpOption { request: sent, .. }] if sent == &request)
    );
    assert!(state.act(action, &feed).is_empty());
}

/// `/model` and the model key on an ACP session opened the Pi model list, whose IDs the agent
/// never advertised. They open the negotiated model setting in Details, or say why there is none.
#[test]
fn acp_model_opens_the_negotiated_setting_or_says_why() {
    use super::{CommandAction, Cx, Facts, SessionRole, Ui};

    let session = Id::from(SESSION);
    let with = |options: serde_json::Value| {
        let mut feed = permission(false);
        let live = feed.live.get_mut(SESSION).unwrap().state.as_mut().unwrap();
        live.cards.clear();
        live.open = false;
        live.can = vec![Capability {
            id: "acp_option".into(),
            unavailable: None,
        }];
        live.acp =
            Some(serde_json::from_value(json!({ "requested": {}, "options": options })).unwrap());
        feed
    };
    let feed = with(json!([{"id":"model", "name":"Model", "category":"model",
        "current_value":"m-1", "values":[{"id":"m-1", "name":"One"}, {"id":"m-2", "name":"Two"}]}]));
    let facts = Facts {
        role: SessionRole::Build,
        task: None,
    };
    let env = Env {
        conn: Conn::Healthy,
        form: Form::Desktop,
    };
    let opens = Action::Command(CommandAction::AcpModel(session.clone()));
    let ui = Ui::default();
    let cx = Cx::new(&feed, &ui, &session, env, &facts);
    assert_eq!(
        super::keys::press("mod+shift+m", &cx, false),
        Some(opens.clone())
    );
    let typed = Ui {
        draft: "/model".into(),
        ..Ui::default()
    };
    let cx = Cx::new(&feed, &typed, &session, env, &facts);
    let menu = super::slash(&cx, &super::actions(&cx)).expect("the menu opens");
    let row = &menu.rows[menu.at.unwrap()];
    assert_eq!(row.command, "/model");
    assert!(row.unavailable.is_none());
    assert_eq!(row.run.last(), Some(&opens));
    let mut state = State::default();
    assert!(state.act(opens.clone(), &feed).is_empty());
    assert_eq!(state.panel.open, Some(true));

    let modeless = with(json!([{"id":"mode", "name":"Mode", "category":"mode",
        "current_value":"a", "values":[{"id":"a", "name":"A"}]}]));
    let cx = Cx::new(&modeless, &typed, &session, env, &facts);
    let menu = super::slash(&cx, &super::actions(&cx)).expect("the menu opens");
    assert!(
        menu.rows
            .iter()
            .find(|row| row.command == "/model")
            .and_then(|row| row.unavailable.clone())
            .is_some_and(|why| why.contains("model setting"))
    );
    let mut state = State::default();
    state.act(opens, &modeless);
    assert_eq!(state.panel.open, None);
    assert!(format!("{:?}", state.ui(SESSION).notices).contains("does not advertise a model"));
}
