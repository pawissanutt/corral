use std::{fs, os::unix::net::UnixStream, time::Duration};

use corral_protocol::{
    self as wire,
    config::{
        self, ConfigCheck, ConfigCheckProblem, ConfigRouteOutcome, ConfigRoutePreview,
        ConfigRouteStepKind,
    },
    frame::read_frame,
    rpc::{self, ResponseOutcome},
};
use corral_types::Refusal;
use serde_json::{Value, json};

use crate::{app::dispatch, conn::Peer, tests::Fixture, topics::Subscriptions};

fn call(fixture: &Fixture, method: &str, params: Value) -> ResponseOutcome {
    let (mut conn, mut reader) = UnixStream::pair().unwrap();
    reader
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let shared = fixture.shared();
    dispatch::serve(
        &mut conn,
        &Peer::Unix,
        shared,
        rpc::Request {
            jsonrpc: rpc::JSONRPC.into(),
            id: json!(1),
            method: method.into(),
            params,
        },
        None,
        &mut Subscriptions::new(shared),
    )
    .unwrap();
    let frame = read_frame(&mut reader).unwrap().unwrap();
    serde_json::from_slice::<rpc::Response>(&frame.payload)
        .unwrap()
        .outcome
}

fn ok(fixture: &Fixture, method: &str, params: Value) -> Value {
    let ResponseOutcome::Result { result } = call(fixture, method, params) else {
        panic!("expected successful {method} RPC");
    };
    result
}

#[test]
fn config_check_uses_put_candidate_and_attributes_problems_to_draft_fragments_without_saving() {
    let fixture = Fixture::new();
    let state = fixture.root().join(crate::STATE_DIR);
    fs::create_dir(state.join("config")).unwrap();
    fs::write(
        state.join("config/profiles.toml"),
        "[profiles.draft]\nharness = 'pi'\n",
    )
    .unwrap();
    let before = crate::config::get(fixture.shared()).unwrap();
    let daemon_revision = fixture.shared().revision();

    let toml = "[defaults]\nprofile = 'draft'\n";
    let check: ConfigCheck =
        serde_json::from_value(ok(&fixture, config::CONFIG_CHECK, json!({"toml": toml}))).unwrap();
    assert!(check.ok && check.problems.is_empty()); // Put preserves the unlisted fragment.

    let mut params = json!({"toml": toml, "files": [
        {"name": "config/routes.toml", "toml": "[[routing]]\nprofile = 'missing'\n"},
        {"name": "config/profiles.toml", "toml": "", "delete": true}
    ]});
    let check: ConfigCheck =
        serde_json::from_value(ok(&fixture, config::CONFIG_CHECK, params.clone())).unwrap();
    assert!(!check.ok);
    assert!(check.problems.iter().any(|problem| problem.file.as_deref()
        == Some("config/routes.toml")
        && problem.key.as_deref() == Some("routing[0].profile")));
    assert!(
        check
            .problems
            .iter()
            .any(|problem| problem.key.as_deref() == Some("defaults.profile"))
    );

    params["revision"] = json!(before.revision);
    let ResponseOutcome::Error { error } = call(&fixture, config::CONFIG_PUT, params) else {
        panic!("expected invalid config.put to refuse");
    };
    assert_eq!(error.code, rpc::ErrorCode::Refused);
    let refusal: Refusal = serde_json::from_value(error.data.unwrap()).unwrap();
    let problems: Vec<_> = refusal
        .problems
        .unwrap()
        .into_iter()
        .map(|problem| ConfigCheckProblem {
            file: problem.file,
            key: problem.key,
            message: problem.message,
        })
        .collect();
    assert_eq!(check.problems, problems);
    assert_eq!(crate::config::get(fixture.shared()).unwrap(), before);
    assert_eq!(fixture.shared().revision(), daemon_revision);
}

#[test]
fn config_route_preview_traces_the_draft_and_returns_parse_problems_without_saving() {
    let fixture = Fixture::new();
    let before = crate::config::get(fixture.shared()).unwrap();
    let daemon_revision = fixture.shared().revision();
    let caps = [config::CONFIG_CHECK_V1, config::CONFIG_ROUTE_PREVIEW_V1];
    let welcome = dispatch::welcome(
        fixture.shared(),
        wire::Hello {
            proto: wire::Proto {
                major: wire::PROTO_MAJOR,
                minor: wire::PROTO_MINOR,
            },
            caps: caps.into_iter().map(str::to_owned).collect(),
            client: wire::ClientInfo {
                kind: "test".into(),
                version: "test".into(),
            },
        },
    );
    assert_eq!(welcome.caps, caps);

    let mut params = json!({"toml": "", "files": [{
        "name": "config/routing.toml",
        "toml": "[[routing]]\ntitle_regex = '^Fix'\ndifficulty = ['hard']\nprofile = 'generic'\n",
    }], "task": {"title": "Fix gate timeout", "difficulty": "hard"}});
    let result = ok(&fixture, config::CONFIG_ROUTE_PREVIEW, params.clone());
    assert_eq!(result["steps"][3]["step"], "rule");
    assert_eq!(result["steps"][3]["index"], 0);
    let preview: ConfigRoutePreview = serde_json::from_value(result).unwrap();
    assert_eq!(preview.profile.as_deref(), Some("generic"));
    assert_eq!(
        preview.steps[3].step,
        ConfigRouteStepKind::Rule { index: 0 }
    );
    assert_eq!(preview.steps[3].outcome, ConfigRouteOutcome::Matched);
    assert!(preview.refusal.is_none());

    params["files"][0]["toml"] = json!("[[routing]");
    let preview: ConfigRoutePreview =
        serde_json::from_value(ok(&fixture, config::CONFIG_ROUTE_PREVIEW, params)).unwrap();
    assert!(preview.profile.is_none() && preview.steps.is_empty());
    assert!(preview.refusal.unwrap().contains("config/routing.toml"));
    assert_eq!(crate::config::get(fixture.shared()).unwrap(), before);
    assert_eq!(fixture.shared().revision(), daemon_revision);
}

#[test]
fn config_route_preview_refuses_a_stale_saved_set_revision() {
    let fixture = Fixture::new();
    let dir = fixture.root().join(crate::STATE_DIR).join("config");
    fs::create_dir(&dir).unwrap();
    let fragment = dir.join("routing.toml");
    let docs = "[[routing]]\nkind = ['docs']\nprofile = 'generic'\n";
    let bug = "[[routing]]\nkind = ['bug']\nprofile = 'generic'\n";
    fs::write(&fragment, format!("{docs}{bug}")).unwrap();
    let before = crate::config::get(fixture.shared()).unwrap();
    fs::write(&fragment, format!("{bug}{docs}")).unwrap();
    let current = crate::config::get(fixture.shared()).unwrap();
    assert_ne!(before.revision, current.revision);
    assert_eq!(before.toml, current.toml);

    let mut params = json!({"revision": before.revision, "toml": before.toml,
        "task": {"title": "Fix a crash", "kind": "bug"}});
    let preview: ConfigRoutePreview =
        serde_json::from_value(ok(&fixture, config::CONFIG_ROUTE_PREVIEW, params.clone())).unwrap();
    assert!(preview.refusal.is_some());
    assert!(preview.steps.is_empty());
    assert!(preview.profile.is_none());

    params["revision"] = json!(current.revision);
    let preview: ConfigRoutePreview =
        serde_json::from_value(ok(&fixture, config::CONFIG_ROUTE_PREVIEW, params)).unwrap();
    assert!(preview.refusal.is_none());
    assert_eq!(preview.profile.as_deref(), Some("generic"));
    assert!(
        preview
            .steps
            .iter()
            .any(|row| row.step == ConfigRouteStepKind::Rule { index: 0 }
                && row.outcome == ConfigRouteOutcome::Matched)
    );
}
