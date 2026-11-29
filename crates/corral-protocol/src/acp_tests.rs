use super::*;
use crate::{
    detail::{CardKind, SessionCard},
    rows::SettingsSnapshot,
    session_host::SessionCardAnswer,
    session_state::SessionState,
};
use serde_json::{Value, json};

const AT: &str = "2026-01-01T00:00:00Z";

fn legacy_card() -> Value {
    json!({"id":"h2:4:3", "kind":"confirm", "title":"Confirm?", "body_more":false, "opened_at":AT})
}

fn permission_card() -> Value {
    let mut card = legacy_card();
    card["kind"] = json!("permission");
    card["permission"] = json!({
        "harness":"example", "action":"Read file", "paths":["./notes <not markup>.txt"]
    });
    card["questions"] = json!([{
        "text":"Authorize this request?", "multi":false, "free_text":false,
        "options":[
            {"id":"allow_once", "label":"Allow once", "destructive":false},
            {"id":"deny", "label":"Deny", "destructive":false}
        ]
    }]);
    card
}

#[test]
fn acp_legacy_messages_round_trip_without_new_fields() {
    let old = json!({"here":false,"profile":"design"});
    let decoded: crate::build::BuildStart = serde_json::from_value(old.clone()).unwrap();
    assert!(decoded.harness_profile.is_none() && decoded.acp_mode.is_none());
    assert_eq!(serde_json::to_value(decoded).unwrap(), old);
    let old = json!({"project":"repo"});
    let decoded: crate::build::CodeStart = serde_json::from_value(old.clone()).unwrap();
    assert!(decoded.harness_profile.is_none() && decoded.acp_mode.is_none());
    assert_eq!(serde_json::to_value(decoded).unwrap(), old);

    let old = legacy_card();
    let decoded: SessionCard = serde_json::from_value(old.clone()).unwrap();
    assert!(decoded.permission.is_none());
    assert!(decoded.permission_choices().is_none());
    assert_eq!(serde_json::to_value(decoded).unwrap(), old);

    let old = json!({"config":{}, "listener":null, "devices":[], "automations":[]});
    let decoded: SettingsSnapshot = serde_json::from_value(old.clone()).unwrap();
    assert!(decoded.acp_probes.is_empty());
    assert_eq!(serde_json::to_value(decoded).unwrap(), old);

    let old = json!({
        "mode":"interactive", "turn":0, "open":false, "paused":false,
        "usage":{"tokens":0, "cost_partial":false, "context_tokens":0, "context_window":0},
        "queue_total":0, "children":{"live":0, "waiting":0, "total":0},
        "jobs":{"live":0, "waiting":0, "total":0}
    });
    let decoded: SessionState = serde_json::from_value(old.clone()).unwrap();
    assert!(decoded.acp.is_none());
    assert!(decoded.acp_permission_receipts.is_empty());
    assert_eq!(serde_json::to_value(decoded).unwrap(), old);
}

#[test]
fn acp_probe_keeps_startup_request_distinct_from_agent_effective_value() {
    // The host's prompt-free probe stdout has this same outcome shape.
    let outcome = json!({"status":"ok", "settings":{
        "requested": {"model":"preferred/model"},
        "options":[{
            "id":"Vendor.Config.9", "name":"Execution policy", "category":"mode",
            "current_value":"opaque/standard", "values":[{"id":"opaque/standard", "name":"Standard"}]
        }]
    }});
    let wire = json!({"profile":"safe-profile", "probed_at":AT, "outcome":outcome});
    let probe: AcpProbe = serde_json::from_value(wire.clone()).unwrap();
    let AcpProbeOutcome::Ok { settings } = &probe.outcome else {
        panic!("expected negotiated catalog");
    };
    assert_eq!(settings.requested.mode, None);
    assert_eq!(settings.options[0].current_value, "opaque/standard");
    assert_eq!(serde_json::to_value(probe).unwrap(), wire);

    let option = json!({"id":"s-1", "config_id":"Vendor.Config.9", "value":"opaque/another",
        "expected_value":"opaque/standard"});
    let request: SessionAcpOption = serde_json::from_value(option.clone()).unwrap();
    assert_eq!(serde_json::to_value(request).unwrap(), option);
    let mut no_precondition = option;
    no_precondition
        .as_object_mut()
        .unwrap()
        .remove("expected_value");
    assert!(serde_json::from_value::<SessionAcpOption>(no_precondition).is_err());
}

#[test]
fn acp_future_observations_cannot_become_success_or_approval() {
    let outcome: AcpProbeOutcome =
        serde_json::from_value(json!({"status":"future", "secret":"discard"})).unwrap();
    assert_eq!(outcome, AcpProbeOutcome::Other);
    assert_eq!(
        serde_json::to_value(outcome).unwrap(),
        json!({"status":"other"})
    );
    let failure: AcpProbeOutcome =
        serde_json::from_value(json!({"status":"error", "reason":"unknown"})).unwrap();
    assert_eq!(
        failure,
        AcpProbeOutcome::Error {
            reason: AcpProbeFailure::Other
        }
    );
    let receipt: AcpPermissionReceipt = serde_json::from_value(json!({
        "card_id":"p-1", "turn":1, "timestamp":AT, "decision":"future", "reason":"future"
    }))
    .unwrap();
    assert_eq!(receipt.decision, AcpPermissionDecision::Other);
    assert_eq!(receipt.reason, AcpPermissionReason::Other);
    let mut unknown = permission_card();
    unknown["kind"] = json!("future_permission");
    let card: SessionCard = serde_json::from_value(unknown).unwrap();
    assert_eq!(card.kind, CardKind::Other);
    assert!(card.permission_choices().is_none());
}

#[test]
fn acp_permission_answer_is_exact_and_never_falls_back_to_generic_card() {
    use AcpPermissionChoice::{AllowOnce, Deny};

    let wire = permission_card();
    let card: SessionCard = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(serde_json::to_value(&card).unwrap(), wire);
    assert_eq!(card.permission_choices(), Some(vec![AllowOnce, Deny]));
    let allow = json!({"id":"s-1", "card":"h2:4:3", "answers":[{"options":["allow_once"]}]});
    let check = |json, card| {
        let parsed: SessionCardAnswer = serde_json::from_value(json).unwrap();
        parsed.permission_choice(card)
    };
    assert_eq!(check(allow.clone(), &card), Some(AllowOnce));

    for (key, value) in [
        ("card", json!("h1:4:3")),
        ("dismiss", json!(true)),
        ("expected_model", json!("")),
        ("answers", json!([])),
        ("answers", json!([{"options":["allow_once"],"text":""}])),
        ("answers", json!([{"options":["allow_once","deny"]}])),
        ("answers", json!([{"options":["allow_always"]}])),
        (
            "answers",
            json!([{"options":["allow_once"]},{"options":["deny"]}]),
        ),
    ] {
        let mut invalid = allow.clone();
        invalid[key] = value;
        assert_eq!(check(invalid, &card), None, "{key}");
    }

    let mut clipped = card.clone();
    clipped.body_more = true;
    assert_eq!(clipped.permission_choices(), Some(vec![Deny]));
    assert_eq!(check(allow.clone(), &clipped), None);
    assert_eq!(
        check(
            json!({"id":"s-1","card":"h2:4:3","answers":[{"options":["deny"]}]}),
            &clipped
        ),
        Some(Deny)
    );

    let mut deny_only = card.clone();
    deny_only.questions[0].options.remove(0);
    assert_eq!(check(allow.clone(), &deny_only), None);
    let mut malformed = card.clone();
    let duplicate = malformed.questions[0].options[0].clone();
    malformed.questions[0].options.push(duplicate);
    assert_eq!(check(allow.clone(), &malformed), None);
    let mut wrong_label = card.clone();
    wrong_label.questions[0].options[0].label = "OK".into();
    assert_eq!(check(allow, &wrong_label), None);
}
