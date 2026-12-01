//! Exercise enrolled and legacy clients against the daemon's real launch path.
use super::*;
use corral_protocol::{
    build::{BUILD_PROFILE_V1, BUILD_REMOVE, BUILD_START, BuildMode, CODE_RESUME, CODE_START},
    detail::{DetailBody, DetailReply, HostPresence, SessionPage},
    rows::{AssistantLocation, AssistantRow, AssistantState},
    rpc::ErrorCode,
    session::{SESSION_RELAUNCH, SESSION_TERMINATE},
    session_host::{InputDisposition, SESSION_SEND, SessionSent},
};
use std::os::unix::fs::PermissionsExt;

fn hello(client: &mut Client, caps: &[&str]) -> wire::Welcome {
    client.ok(
        wire::HELLO,
        wire::Hello {
            proto: wire::Proto {
                major: wire::PROTO_MAJOR,
                minor: wire::PROTO_MINOR,
            },
            client: wire::ClientInfo {
                kind: "app".into(),
                version: "fixture".into(),
            },
            caps: caps.iter().map(|cap| (*cap).to_owned()).collect(),
        },
    )
}

fn enroll(client: &mut Client) {
    let _: wire::device::DeviceInfo = client.ok(
        wire::device::DEVICE_ENROL,
        json!({"name":"Fixture", "app_version":"fixture"}),
    );
}

fn detail(client: &mut Client, id: &str) -> SessionPage {
    let reply: DetailReply = client.ok(wire::app::DETAIL_GET, json!({"kind":"session", "id":id}));
    let Some(DetailBody::Session(page)) = reply.body else {
        panic!("missing session page")
    };
    page
}

#[test]
fn acp_explicit_build_and_code_start_send_read_and_stop_with_checkout_ownership() {
    let fixture = Fixture::with_repository();
    let shared = fixture.shared();
    let host = fixture.root().join("corral-pi-fixture");
    fs::write(&host, include_bytes!("acp_launch_host.py")).unwrap();
    fs::set_permissions(&host, fs::Permissions::from_mode(0o700)).unwrap();
    shared.acp_host_override.set(host.clone()).unwrap();
    let config = fixture.root().join(crate::STATE_DIR).join("corral.toml");
    let mut toml = fs::read_to_string(&config).unwrap();
    let missing_agent = fixture.root().join("absent-agent-fixture");
    toml += &format!(
        r#"
[harnesses.fake]
acp_argv = [{:?}, "--secret-fixture-only"]
[profiles.external]
harness = "fake"
acp_mode = "profile mode"
model = "Opaque model ID"
effort = "effort:profile"
[harnesses.missing]
acp_argv = [{:?}, "--do-not-leak"]
[profiles.missing]
harness = "missing"
"#,
        host.to_str().unwrap(),
        missing_agent.to_str().unwrap()
    );
    fs::write(config, toml).unwrap();

    let sock = fixture.unix_server();
    let mut owner = Client::connect(&sock);
    let mut old = Client::connect(&sock);
    assert_eq!(
        hello(&mut owner, &[wire::SESSION_ACP_V1, BUILD_PROFILE_V1]).caps,
        [wire::SESSION_ACP_V1, BUILD_PROFILE_V1]
    );
    assert!(hello(&mut old, &[wire::ACP_WORKBENCH_V1]).caps.is_empty());
    let mut workbench = Client::connect(&sock);
    assert_eq!(
        hello(
            &mut workbench,
            &[
                wire::SESSION_ACP_V1,
                wire::app::ACP_SETTINGS_V1,
                wire::ACP_WORKBENCH_V1
            ]
        )
        .caps,
        [
            wire::SESSION_ACP_V1,
            wire::app::ACP_SETTINGS_V1,
            wire::ACP_WORKBENCH_V1
        ]
    );
    // Composer image uploads reach ACP Build/Code without native Pi Chat.
    let attach = corral_protocol::attachment::ASSISTANT_ATTACH_V1;
    let mut images = Client::connect(&sock);
    assert_eq!(
        hello(&mut images, &[wire::SESSION_ACP_V1, attach]).caps,
        [wire::SESSION_ACP_V1, attach]
    );
    let code_req = json!({"project":"demo", "profile":"external", "name":"code-fixture"});
    let build_req = json!({"project":"demo", "harness_profile":"external", "name":"fixture", "here":false,
                          "model":"model override", "acp_mode":"override:mode"});
    assert_eq!(
        owner.call(CODE_START, &code_req).unwrap_err().code,
        ErrorCode::Unauthenticated
    );
    enroll(&mut owner);
    enroll(&mut old);
    enroll(&mut images);
    for (method, req) in [(BUILD_START, &build_req), (CODE_START, &code_req)] {
        let error = old.call(method, req).unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidParams);
        assert!(error.message.contains(wire::SESSION_ACP_V1));
    }
    for (method, req) in [
        (
            BUILD_START,
            json!({"here":false, "harness_profile":"external", "profile":"pi"}),
        ),
        (
            CODE_START,
            json!({"project":"demo", "harness_profile":"external", "profile":"pi"}),
        ),
    ] {
        let error = owner.call(method, req).unwrap_err();
        assert_eq!(error.code, ErrorCode::Refused);
        assert_eq!(
            error.message,
            "Send one profile, not both profile and harness_profile"
        );
    }
    for (method, req) in [
        (BUILD_START, json!({"here":false,"acp_mode":"auto"})),
        (
            BUILD_START,
            json!({"here":false,"harness_profile":"external","fallback":[]}),
        ),
        (
            CODE_START,
            json!({"project":"demo","harness_profile":"generic"}),
        ),
        (
            CODE_START,
            json!({"project":"demo","harness_profile":"external","effort":" "}),
        ),
    ] {
        assert!(owner.call(method, req).is_err());
    }
    let build_root = shared.build_data_root().unwrap().join("build");
    assert!(
        !build_root.exists(),
        "no unauthorized or ambiguous request may reserve a session"
    );
    let failure = owner
        .call(
            CODE_START,
            json!({"project":"demo","harness_profile":"missing"}),
        )
        .unwrap_err();
    let failure = serde_json::to_string(&failure).unwrap();
    assert!(
        failure.contains("agent") && !failure.contains("--do-not-leak"),
        "{failure}"
    );
    let failure = owner
        .call(
            CODE_START,
            json!({"project":"demo","harness_profile":"external",
                                              "acp_mode":"unsupported-mode-fixture"}),
        )
        .unwrap_err();
    let failure = serde_json::to_string(&failure).unwrap();
    assert!(
        failure.contains("requested option not advertised")
            && !failure.contains("--secret-fixture-only"),
        "{failure}"
    );

    let repo = fixture.root().join("repo").canonicalize().unwrap();
    let build: AssistantRow = owner.ok(BUILD_START, &build_req);
    let code: AssistantRow = owner.ok(CODE_START, &code_req);
    let duplicate = owner.call(CODE_START, &code_req).unwrap_err();
    assert!(
        serde_json::to_string(&duplicate)
            .unwrap()
            .contains("possible writer")
    );
    let duplicate_build = owner
        .call(
            BUILD_START,
            json!({"project":"demo", "harness_profile":"external", "here":true}),
        )
        .unwrap_err();
    assert!(
        serde_json::to_string(&duplicate_build)
            .unwrap()
            .contains("possible writer")
    );

    for (row, mode, dir, expected) in [
        (
            build,
            BuildMode::Build,
            repo.join(".worktrees/build-fixture"),
            json!({"mode":"override:mode", "model":"model override", "effort":"effort:profile"}),
        ),
        (
            code,
            BuildMode::Code,
            repo.clone(),
            json!({"mode":"profile mode", "model":"Opaque model ID", "effort":"effort:profile"}),
        ),
    ] {
        let id = row.id;
        assert!(crate::sessions::is_build(&id));
        assert_eq!(row.state, AssistantState::Ready);
        assert_eq!(row.live_in, AssistantLocation::Daemon);
        assert!(row.cost_usd.is_none());
        assert_eq!(row.profile.as_deref(), Some("external"));
        let facts = row.build.unwrap();
        assert_eq!(facts.harness.as_deref(), Some("acp"));
        assert_eq!(facts.mode, mode);
        assert_eq!(Path::new(&facts.worktree), dir.as_path());
        assert!(facts.base.is_some());
        assert_eq!(fs::read_to_string(dir.join("note")).unwrap(), "base\n");
        let observed: Value = serde_json::from_slice(
            &fs::read(build_root.join(&id).join("observed-options.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(observed, expected);
        let send: SessionSent = owner.ok(
            SESSION_SEND,
            json!({"id":id,"cmd_id":"launch:fixture","text":"routed input","policy":"follow_up"}),
        );
        assert_eq!(send.disposition, InputDisposition::Started);
        assert_eq!(send.entry, format!("{id}/input/launch:fixture"));
        // The host refuses the image outright, so its new copy leaves the session store.
        let png = b"\x89PNG\r\n\x1a\nfixture";
        let sha256 = format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(png));
        let upload = format!("image-{id}");
        let _: Value = images.ok(
            corral_protocol::attachment::ATTACHMENT_BEGIN,
            json!({"upload":upload, "kind":"image", "name":"dot.png", "media_type":"image/png",
                   "bytes":png.len(), "sha256":sha256}),
        );
        let data = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, png);
        let _: Value = images.ok(
            corral_protocol::attachment::ATTACHMENT_PUT,
            json!({"upload":upload, "offset":0, "data":data}),
        );
        let refused = images
            .call(
                SESSION_SEND,
                json!({"id":id, "cmd_id":"image:fixture", "text":"look", "policy":"steer",
                       "attachments":[{"kind":"upload", "upload":upload, "sha256":sha256}]}),
            )
            .unwrap_err();
        assert!(
            refused.message.contains("does not accept image input"),
            "{}",
            refused.message
        );
        let store = build_root.join(&id).join("runtime/attachments");
        assert!(store.is_dir());
        assert!(!store.join(&sha256).exists());
        // A draft that escapes past the room images need is refused before the host is asked,
        // typed, so the app puts its batch back.
        let framed = images
            .call(
                SESSION_SEND,
                json!({"id":id, "cmd_id":"image:framed", "text":"\u{1}".repeat(9 * 1024),
                       "policy":"steer",
                       "attachments":[{"kind":"upload", "upload":upload, "sha256":sha256}]}),
            )
            .unwrap_err();
        let refusal: corral_types::Refusal =
            serde_json::from_value(framed.data.clone().expect(&framed.message)).unwrap();
        assert_eq!(refusal.reason, "ACP input exceeds v2 framing bound");
        let live = detail(&mut owner, &id);
        assert_eq!(live.host, HostPresence::Running);
        assert!(live.replyable);
        assert_eq!(live.messages.len(), 2);
        assert!(
            serde_json::to_string(&live.messages[1])
                .unwrap()
                .contains("fixture response")
        );
        owner.ok::<()>(SESSION_TERMINATE, json!({"id":id}));
        let retained = detail(&mut owner, &id);
        assert_ne!(retained.host, HostPresence::Running);
        assert!(!retained.replyable);
        assert_eq!(retained.messages, live.messages);
        let resume = if mode == BuildMode::Code {
            CODE_RESUME
        } else {
            SESSION_RELAUNCH
        };
        assert!(owner.call(resume, json!({"id":id})).is_err());
        assert!(
            owner
                .call(BUILD_REMOVE, json!({"id":id,"dry_run":false}))
                .is_err()
        );
    }
}
