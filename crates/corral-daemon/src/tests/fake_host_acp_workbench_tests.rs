use super::FakeAcp;
use crate::{tests::Fixture, views};
use corral_protocol::{
    app::ACP_WORKBENCH_V1,
    detail::{CommandSource, DetailBody, DetailRef},
    session_host::SessionCardAnswer,
};
use serde_json::json;

const NONCE: &str = "aaaaaaaa-aaaa-4aaa-aaaa-aaaaaaaaaaaa";

#[test]
fn acp_text_upload_requires_both_caps_and_definitive_refusal_releases_its_copy() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use corral_protocol::{
        attachment::{AttachmentBegin, AttachmentKind, AttachmentPut},
        session_host::InputDisposition,
    };
    use sha2::{Digest, Sha256};

    let fixture = Fixture::new();
    let shared = fixture.shared();
    let host = FakeAcp::start(shared, false, FakeAcp::INSTANCE);
    // Staging is available on an ACP-only installation, without native Pi Chat.
    shared
        .acp_host_override
        .set(host.dir.join("session.json"))
        .unwrap();
    let bytes = b"file text";
    let sha256 = format!("{:x}", Sha256::digest(bytes));
    let owner = "device";
    crate::assistant::attach_begin(
        shared,
        owner,
        AttachmentBegin {
            upload: "one".into(),
            kind: AttachmentKind::File,
            name: "one.txt".into(),
            media_type: "text/plain".into(),
            bytes: bytes.len() as u64,
            sha256: sha256.clone(),
        },
    )
    .unwrap();
    crate::assistant::attach_put(
        shared,
        owner,
        AttachmentPut {
            upload: "one".into(),
            offset: 0,
            data: STANDARD.encode(bytes),
        },
    )
    .unwrap();
    let send = |workbench, cmd_id, text| {
        crate::sessions::send(shared, owner, workbench,
        serde_json::from_value(json!({"id":FakeAcp::ID,"cmd_id":cmd_id,"text":text,"policy":"follow_up","attachments":[{"kind":"upload","upload":"one","sha256":sha256}]})).unwrap())
    };
    let kept = host.dir.join("runtime/attachments").join(&sha256);
    assert!(send(true, "one", "no host capability").is_err());
    host.hello.lock().unwrap()["capabilities"] = json!({"text_attachment":true});
    assert!(send(false, "two", "no client capability").is_err());
    assert!(!kept.exists());
    assert!(
        host.requests
            .lock()
            .unwrap()
            .iter()
            .all(|r| r["command"] == "hello")
    );
    assert!(send(true, "three", "while busy").is_err());
    assert!(!kept.exists());
    assert_eq!(
        send(true, "four", "now idle").unwrap().disposition,
        InputDisposition::Started
    );
    assert_eq!(std::fs::read(&kept).unwrap(), bytes);
    let requests = host.requests.lock().unwrap();
    let attached = requests
        .iter()
        .filter(|r| r["command"] == "submit_input")
        .map(|r| &r["args"]["attachments"]);
    let expected = json!([{"kind":"file","id":"a1","name":"one.txt","media_type":"text/plain","bytes": bytes.len(),"sha256":sha256}]);
    assert_eq!(attached.collect::<Vec<_>>(), [&expected, &expected]);
}

#[test]
fn acp_workbench_reads_require_both_client_and_host_negotiation() {
    use DetailRef::*;
    let fixture = Fixture::new();
    let shared = fixture.shared();
    let host = FakeAcp::start(shared, false, FakeAcp::INSTANCE);
    let id = || FakeAcp::ID.into();
    let read = |target, workbench| {
        views::detail_for_client(
            shared,
            corral_protocol::detail::DetailGet {
                target,
                page: None,
                etag: None,
            },
            Default::default(),
            workbench,
            None,
        )
    };
    for target in [
        SessionCommands { id: id() },
        SessionPlan { id: id() },
        SessionChanges {
            id: id(),
            comparison: corral_protocol::detail::ChangesComparison::All,
            scope: None,
        },
        SessionChangeFile {
            id: id(),
            comparison: corral_protocol::detail::ChangesComparison::All,
            scope: None,
            path: "file.txt".into(),
        },
    ] {
        assert!(
            read(target, false)
                .unwrap_err()
                .to_string()
                .contains(ACP_WORKBENCH_V1)
        );
    }
    assert!(host.requests.lock().unwrap().is_empty());
    assert!(read(SessionCommands { id: id() }, true).is_err());
    assert!(
        host.requests
            .lock()
            .unwrap()
            .iter()
            .all(|r| r["command"] == "hello")
    );
    host.hello.lock().unwrap()["capabilities"] = json!({"commands":true});
    let Some(DetailBody::SessionCommands(commands)) =
        read(SessionCommands { id: id() }, true).unwrap().body
    else {
        panic!("expected harness commands");
    };
    assert_eq!(commands.commands[0].source, CommandSource::Host);
    assert_eq!(commands.commands[0].name, "fixture");
}

#[test]
fn acp_questions_require_enrollment_workbench_and_exact_generation_and_capability() {
    use crate::sessions::forward::{AcpControlError, card_answer};
    let fixture = Fixture::new();
    let shared = fixture.shared();
    let host = FakeAcp::start(shared, false, FakeAcp::INSTANCE);
    let question = |prefix, generation| -> SessionCardAnswer {
        serde_json::from_value(json!({"id":FakeAcp::ID,
            "card":format!("{prefix}:{generation}:{NONCE}"), "answers":[{"text":"answer"}]}))
        .unwrap()
    };
    let valid = question("acp-question", FakeAcp::INSTANCE);
    let stale = question("acp-question", "old-generation");
    let wrong_prefix = question("question", FakeAcp::INSTANCE);
    let decide = |negotiated, request| card_answer(shared, Some("device"), negotiated, request);
    assert!(decide(false, valid.clone()).is_err());
    assert!(card_answer(shared, None, true, valid.clone()).is_err());
    assert!(decide(true, stale).unwrap_err().is::<AcpControlError>());
    assert!(decide(true, wrong_prefix).is_err());
    assert!(host.requests.lock().unwrap().is_empty());
    assert!(decide(true, valid.clone()).is_err());
    assert!(
        host.requests
            .lock()
            .unwrap()
            .iter()
            .all(|r| r["command"] == "hello")
    );
    host.hello.lock().unwrap()["capabilities"] = json!({"questions":true});
    let mut permission = question("acp-permission", FakeAcp::INSTANCE);
    assert!(
        decide(true, permission.clone()).is_err(),
        "permission IDs cannot accept question text"
    );
    permission.answers[0].text = None;
    permission.answers[0].options = vec!["deny".into()];
    assert!(
        decide(true, permission).is_err(),
        "question-only hello cannot route a permission answer"
    );
    assert!(
        host.requests
            .lock()
            .unwrap()
            .iter()
            .all(|r| r["command"] == "hello")
    );
    assert_eq!(decide(true, valid.clone()).unwrap().status, "answered");
    assert_eq!(
        decide(
            true,
            SessionCardAnswer {
                dismiss: true,
                answers: vec![],
                ..valid
            }
        )
        .unwrap()
        .status,
        "dismissed"
    );
}
