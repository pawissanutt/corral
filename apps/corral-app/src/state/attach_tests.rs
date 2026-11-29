use corral_protocol::assistant::SendAttachment;
use corral_protocol::attachment::AttachmentKind;
use corral_protocol::session_state::SendPolicy;
use corral_types::Refusal;

use super::{Batches, restore, settle_batches};
use crate::model::assistant::Staged;
use crate::model::daemon::{ClientError, Feed, Operation, UploadState, UploadStatus};
use crate::model::session::{Action, State};
use crate::model::{Effect, Id};

const SESSION: &str = "B-1";

fn upload(id: &str) -> SendAttachment {
    SendAttachment::Upload {
        upload: id.into(),
        sha256: format!("sha-{id}"),
    }
}

fn refusal(reason: &str) -> Operation {
    Operation {
        method: "session.send".into(),
        loading: false,
        value: None,
        error: Some(ClientError {
            code: "refused".into(),
            message: reason.into(),
        }),
        refusal: Some(Refusal {
            reason: reason.into(),
            next: Vec::new(),
            problems: None,
        }),
    }
}

/// Sends `batch` to `SESSION`, answers it with `operation`, and returns the tray the settled
/// outcome leaves and what it let go.
fn settled(operation: Operation) -> (Vec<Staged>, Batches) {
    let mut feed = Feed::default();
    for id in ["u1", "u2"] {
        feed.uploads.insert(
            Id::from(id),
            UploadState {
                kind: AttachmentKind::Image,
                name: format!("{id}.png"),
                media_type: "image/png".into(),
                bytes: 10,
                sent: 10,
                sha256: format!("sha-{id}"),
                status: UploadStatus::Ready,
            },
        );
    }
    let batch = [
        upload("u1"),
        SendAttachment::Link {
            url: "https://example.com/a".into(),
            title: None,
        },
        upload("u2"),
    ];
    let mut state = State::default();
    let effects = state.act(
        Action::Send {
            session: Id::from(SESSION),
            text: "look at these".into(),
            policy: SendPolicy::FollowUp,
            attachments: batch.to_vec(),
            restore: None,
        },
        &feed,
    );
    let [Effect::SessionSend { key, .. }] = effects.as_slice() else {
        panic!("one send goes out: {effects:?}");
    };
    // While the outcome is pending the send keeps its batch.
    assert_eq!(
        settle_batches(&mut state, &feed, |_| {}),
        Batches::default()
    );
    feed.operations.insert(key.clone(), operation);
    let batches = settle_batches(&mut state, &feed, |state| state.settle(&feed));
    assert_eq!(
        settle_batches(&mut state, &feed, |state| state.settle(&feed)),
        Batches::default(),
        "a batch settles once"
    );
    let mut tray = Vec::new();
    for (session, sent) in &batches.refused {
        assert_eq!(session.as_str(), SESSION);
        restore(&mut tray, sent, &feed);
        restore(&mut tray, sent, &feed);
    }
    (tray, batches)
}

/// The tray was cleared as the send went and the client dropped the uploads' state, so a send
/// another device's turn refused came back as words alone and every image had to be picked
/// again. A refusal whose delivery is unknown, or a success, must not bring them back: that
/// would invite a duplicate send.
#[test]
fn a_definite_refusal_puts_the_sent_batch_back_but_success_and_unknown_delivery_do_not() {
    let (tray, batches) = settled(refusal("another device started a turn"));
    assert_eq!(
        tray,
        [
            Staged::Upload {
                upload: Id::from("u1"),
                kind: AttachmentKind::Image,
                name: "u1.png".into(),
            },
            Staged::Link {
                url: "https://example.com/a".into(),
            },
            Staged::Upload {
                upload: Id::from("u2"),
                kind: AttachmentKind::Image,
                name: "u2.png".into(),
            },
        ]
    );
    assert!(batches.released.is_empty());

    // This device's own refusal before the message left keeps it too.
    let mut here = refusal("the outbox is full");
    here.refusal = None;
    if let Some(error) = &mut here.error {
        error.code = "local_storage".into();
    }
    assert_eq!(settled(here).0.len(), 3);

    let mut success = refusal("");
    success.error = None;
    success.refusal = None;
    success.value = Some(serde_json::json!({}));
    let mut transport = refusal("connection lost");
    transport.refusal = None;
    transport.error = Some(ClientError {
        code: "disconnected".into(),
        message: "connection lost".into(),
    });
    for operation in [
        refusal("ACP input delivery unknown; do not resend automatically"),
        transport,
        success,
    ] {
        let (tray, batches) = settled(operation);
        assert!(tray.is_empty());
        assert_eq!(batches.released, [Id::from("u1"), Id::from("u2")]);
    }
}
