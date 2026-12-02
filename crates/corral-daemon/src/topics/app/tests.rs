use std::fs;

use corral_engine::{NewTask, Op, SessionStatus, Status, Usage};
use corral_protocol::{
    rpc,
    subscription::{RowsDelta, SubAck, SubDelta, SubReset, SubSince},
};

use super::*;
use crate::{conn::Conn, topics::Subscriptions, views::tests::Fixture};

#[derive(Default)]
struct Receiver(Vec<Frame>);

impl Conn for Receiver {
    fn send_frame(&mut self, frame: &Frame) -> Result<()> {
        self.0.push(frame.clone());
        Ok(())
    }
}

fn receive(subs: &mut Subscriptions<'_>) -> Option<SubDelta> {
    let mut receiver = Receiver::default();
    subs.flush(&mut receiver).unwrap();
    assert!(receiver.0.len() < 2);
    receiver.0.pop().map(|frame| {
        assert!(frame.payload.len() <= APP_CONTROL_MAX);
        let message: rpc::Notification<SubDelta> = serde_json::from_slice(&frame.payload).unwrap();
        assert_eq!(message.method, corral_protocol::SUB_DELTA);
        message.params
    })
}

fn start(fixture: &Fixture, topic: Topic) -> (Subscriptions<'_>, SubDelta) {
    let mut subs = Subscriptions::new(&fixture.shared);
    subs.open(SubOpen {
        topic,
        scope: None,
        since: None,
    })
    .unwrap();
    let first = receive(&mut subs).unwrap();
    (subs, first)
}

fn ack(subs: &mut Subscriptions<'_>, topic: Topic, cursor: BoardCursor) {
    subs.ack(SubAck {
        topic,
        cursor,
        scope: None,
    })
    .unwrap();
}

#[test]
fn the_retired_thread_topic_is_not_accepted() {
    let fixture = Fixture::new();
    let mut subs = Subscriptions::new(&fixture.shared);
    let open: SubOpen = serde_json::from_value(serde_json::json!({
        "topic": "thread", "scope": "quick",
    }))
    .unwrap();
    assert_eq!(open.topic, Topic::Other);
    assert!(subs.open(open).is_err());
}

/// A publish after reading the rows, but before parking the connection, must wake its next wait.
#[test]
fn publish_during_row_flush_leaves_a_wake_for_the_connection() {
    struct PublishOnSend<'a>(&'a Shared);
    impl Conn for PublishOnSend<'_> {
        fn send_frame(&mut self, _: &Frame) -> Result<()> {
            self.0.publish();
            Ok(())
        }
    }

    let fixture = Fixture::new();
    let mut subs = Subscriptions::new(&fixture.shared);
    subs.open(SubOpen {
        topic: Topic::Tasks,
        scope: None,
        since: None,
    })
    .unwrap();
    subs.flush(&mut PublishOnSend(&fixture.shared)).unwrap();
    let waker = subs.waker().expect("row subscriber has a connection wake");
    use std::{io::Write, os::fd::AsFd, os::unix::net::UnixStream, time::Duration};
    let (socket, mut peer) = UnixStream::pair().unwrap();
    peer.write_all(b"ack").unwrap();
    let ready = || crate::wake::wait(socket.as_fd(), Some(&waker), Duration::ZERO).unwrap();
    assert!(ready().woken, "publish was lost between row read and wait");
    assert!(
        ready().read(),
        "row publications must not starve ready ACKs"
    );
    waker.wake();
    assert!(
        !ready().read(),
        "a simultaneous queued push still goes first"
    );

    subs.close(corral_protocol::subscription::SubClose {
        topic: Topic::Tasks,
        scope: None,
    });
    assert!(receive(&mut subs).is_none());
    fixture.shared.publish();
    assert!(!waker.take(), "closed row subscriber still notified");
}

#[test]
fn health_delta_tracks_sync_result() {
    let fixture = Fixture::new();
    let (mut subs, SubDelta::Health { cursor, rows, .. }) = start(&fixture, Topic::Health) else {
        panic!("expected health snapshot");
    };
    assert!(rows[0].last_sync_at.is_none());
    ack(&mut subs, Topic::Health, cursor);
    fixture.apply(Op::Sync);
    fixture.shared.finish_sync(true, None);
    let Some(SubDelta::Health { rows, .. }) = receive(&mut subs) else {
        panic!("expected sync health delta");
    };
    assert!(rows[0].runner_reachable);
    assert!(rows[0].last_sync_at.is_some());
}

#[test]
fn tasks_delta_carries_engine_blocked_and_requires_exact_ack() {
    let fixture = Fixture::new();
    fixture.project();
    let id = fixture.named_task("Needs input", Some("demo"));
    let run = fixture.dispatch(&id);
    let (mut subs, SubDelta::Tasks { delta }) = start(&fixture, Topic::Tasks) else {
        panic!("expected tasks");
    };
    assert_eq!(delta.rows[0].task.status, Status::Running);
    assert_eq!(delta.rows[0].run.as_ref().unwrap().id, run.id);
    let excerpt = "Which branch should I target?";
    fixture.runner.set_status(
        run.session.as_ref().unwrap(),
        SessionStatus::Blocked {
            excerpt: excerpt.into(),
        },
    );
    fixture.apply(Op::Sync);
    assert!(receive(&mut subs).is_none());
    assert!(
        subs.ack(SubAck {
            topic: Topic::Tasks,
            cursor: BoardCursor::default(),
            scope: None
        })
        .is_err()
    );
    ack(&mut subs, Topic::Tasks, delta.cursor.clone());
    assert!(
        subs.ack(SubAck {
            topic: Topic::Tasks,
            cursor: delta.cursor,
            scope: None
        })
        .is_err()
    );
    let Some(SubDelta::Tasks { delta }) = receive(&mut subs) else {
        panic!("expected blocked tasks delta");
    };
    let task = &delta.rows[0].task;
    assert_eq!(task.status, Status::Blocked);
    let blocked = task.blocked.as_ref().unwrap();
    assert!(!blocked.reason.is_empty());
    assert_eq!(blocked.detail.as_deref(), Some(excerpt));
    assert!(matches!(&blocked.next[0].op, Op::Reply { id: target, .. } if target == &id));
    assert!(!blocked.next[0].force);
    ack(&mut subs, Topic::Tasks, delta.cursor);
    fixture.apply(Op::Drop { id: id.clone() });
    let Some(SubDelta::Tasks { delta }) = receive(&mut subs) else {
        panic!("expected task removal");
    };
    assert!(delta.rows.is_empty());
    assert_eq!(delta.left, [id]);
}

#[test]
fn tasks_patch_sends_only_changed_rows_against_the_final_acked_observation() {
    let fixture = Fixture::new();
    let target = fixture.named_task("Dependency", None);
    let dependent = fixture.task(NewTask {
        title: "Dependent".into(),
        depends_on: vec![target.clone()],
        ..Default::default()
    });
    let urgent = fixture.task(NewTask {
        title: "Urgent dependent".into(),
        priority: corral_types::Priority::P1,
        depends_on: vec![target.clone()],
        ..Default::default()
    });
    let other = fixture.named_task("Other", None);
    let open = SubOpen {
        topic: Topic::Tasks,
        scope: None,
        since: None,
    };
    let mut sub = Subscriptions::new(&fixture.shared);
    sub.set_capabilities(&[
        corral_protocol::TASKS_V1.into(),
        corral_protocol::TASKS_DELTA_V1.into(),
    ]);
    sub.open(open.clone()).unwrap();
    let mut legacy = Subscriptions::new(&fixture.shared);
    legacy.open(open.clone()).unwrap();
    let page = |sub: &mut Subscriptions<'_>| -> RowsDelta<TaskRow> {
        let Some(SubDelta::Tasks { delta }) = receive(sub) else {
            panic!("expected Tasks page");
        };
        delta
    };
    let ids = |delta: &RowsDelta<TaskRow>| -> Vec<String> {
        delta.rows.iter().map(|row| row.task.id.clone()).collect()
    };
    let first = page(&mut sub);
    let legacy_first = page(&mut legacy);
    assert_eq!(first, legacy_first);
    assert_eq!(
        ids(&first),
        [
            urgent.as_str(),
            target.as_str(),
            dependent.as_str(),
            other.as_str()
        ]
    );
    assert!(!first.more);
    ack(&mut sub, Topic::Tasks, first.cursor);
    ack(&mut legacy, Topic::Tasks, legacy_first.cursor);
    assert!(receive(&mut sub).is_none());

    let edit = |id: &str, title: &str| {
        fixture.apply(Op::Edit {
            id: id.into(),
            edit: corral_types::TaskEdit {
                title: Some(title.into()),
                ..Default::default()
            },
        });
    };
    edit(&target, "Retitled");
    let title = page(&mut sub);
    assert_eq!(ids(&title), [target.as_str()]);
    assert_eq!(title.rows[0].task.title, "Retitled");
    assert!(title.left.is_empty());
    assert!(!title.more);
    assert_eq!(
        ids(&page(&mut legacy)),
        [
            urgent.as_str(),
            target.as_str(),
            dependent.as_str(),
            other.as_str()
        ]
    );

    fixture.apply(Op::Drop { id: target.clone() });
    assert!(receive(&mut sub).is_none(), "one ACK remains in flight");
    ack(&mut sub, Topic::Tasks, title.cursor.clone());
    let derived = page(&mut sub);
    assert_eq!(ids(&derived), [urgent.as_str(), dependent.as_str()]);
    assert!(
        derived
            .rows
            .iter()
            .all(|row| { row.dependencies.as_ref().unwrap()[0].status == Some(Status::Dropped) })
    );
    assert!(derived.more && derived.left.is_empty());
    edit(&other, "Edited during the removal walk");
    assert!(
        sub.ack(SubAck {
            topic: Topic::Tasks,
            cursor: title.cursor,
            scope: None
        })
        .is_err()
    );
    assert!(receive(&mut sub).is_none());
    let rev = derived.cursor.rev;
    ack(&mut sub, Topic::Tasks, derived.cursor);
    let removed = page(&mut sub);
    assert!(removed.rows.is_empty() && !removed.more);
    assert_eq!(removed.left, [target]);
    assert_eq!(removed.cursor.rev, rev);
    ack(&mut sub, Topic::Tasks, removed.cursor);
    let next = page(&mut sub);
    assert_eq!(ids(&next), [other.as_str()]);
    assert_eq!(next.rows[0].task.title, "Edited during the removal walk");
    assert!(!next.more && next.left.is_empty());
    let retired = next.cursor.clone();
    // Reopen while the last page is still in flight.
    sub.open(SubOpen {
        since: Some(SubSince {
            epoch: next.epoch,
            cursor: next.cursor,
        }),
        ..open.clone()
    })
    .unwrap();
    let mut receiver = Receiver::default();
    sub.flush(&mut receiver).unwrap();
    assert_eq!(receiver.0.len(), 1);
    let reset: rpc::Notification<SubReset> =
        serde_json::from_slice(&receiver.0[0].payload).unwrap();
    assert_eq!(reset.method, corral_protocol::SUB_RESET);
    assert_eq!(reset.params.topic, Topic::Tasks);
    sub.open(open).unwrap();
    let reopened = page(&mut sub);
    assert_eq!(
        ids(&reopened),
        [urgent.as_str(), dependent.as_str(), other.as_str()]
    );
    assert!(!reopened.more && reopened.left.is_empty());
    assert!(reopened.cursor.rev > retired.rev);
    assert!(
        sub.ack(SubAck {
            topic: Topic::Tasks,
            cursor: retired,
            scope: None
        })
        .is_err()
    );
    assert!(receive(&mut sub).is_none());
    ack(&mut sub, Topic::Tasks, reopened.cursor);
}

#[test]
fn plans_delta_groups_children_by_status() {
    let fixture = Fixture::new();
    let id = fixture.task(NewTask {
        title: "Plan".into(),
        body: "# Markdown".into(),
        ..Default::default()
    });
    let (mut subs, SubDelta::Plans { delta }) = start(&fixture, Topic::Plans) else {
        panic!("expected plans");
    };
    assert!(delta.rows.is_empty());
    ack(&mut subs, Topic::Plans, delta.cursor);
    fixture.task(NewTask {
        title: "Child".into(),
        parent: Some(id.clone()),
        status: Status::Ready,
        ..Default::default()
    });
    let Some(SubDelta::Plans { delta }) = receive(&mut subs) else {
        panic!("expected parent after its first child");
    };
    let plan = &delta.rows[0];
    assert_eq!(plan.parent.id, id);
    assert_eq!(plan.parent.body, "# Markdown");
    assert_eq!(plan.child_counts[0].status, Status::Ready);
    assert_eq!(plan.child_counts[0].count, 1);
}

#[test]
fn projects_delta_counts_only_open_tasks() {
    let fixture = Fixture::new();
    fixture.project();
    let id = fixture.named_task("Open", Some("demo"));
    let (mut subs, SubDelta::Projects { delta }) = start(&fixture, Topic::Projects) else {
        panic!("expected projects");
    };
    assert_eq!(delta.rows[0].open, 1);
    ack(&mut subs, Topic::Projects, delta.cursor);
    fixture.apply(Op::Drop { id });
    let Some(SubDelta::Projects { delta }) = receive(&mut subs) else {
        panic!("expected project count delta");
    };
    assert_eq!(delta.rows[0].id, "demo");
    assert_eq!(delta.rows[0].open, 0);
}

#[test]
fn acp_inbox_questions_and_count_changes_require_workbench_opt_in() {
    use corral_engine::inbox::SessionCard;
    use corral_protocol::{
        self as wire,
        detail::{DetailBody, DetailGet, DetailRef},
        session_host::{CardAnswer, SessionCardAnswered},
    };
    use corral_types::inbox::{InboxResolution, InboxView, NewHandoff};

    const SESSION: &str = "B-test";
    const CARD: &str = "acp-question:generation:aaaaaaaa-aaaa-4aaa-aaaa-aaaaaaaaaaaa";
    const ANSWER: &str = "private answer marker";
    let fixture = Fixture::new();
    let shared = &fixture.shared;
    // Only a project row and the host-availability check are needed; no Git fixture or host.
    let config = shared.root().join(".corral-next/corral.toml");
    fs::write(&config, "[projects.demo]\npath = \".\"\nbase = \"main\"\n").unwrap();
    shared.acp_host_override.set(config).unwrap();
    let engine = shared.engine().unwrap();
    let handoff = engine
        .inbox_handoff(NewHandoff {
            project: Some("demo".into()),
            task: None,
            title: "Ordinary handoff".into(),
            summary: None,
            artifacts: vec![],
            key: None,
        })
        .unwrap();
    engine
        .inbox_session_cards(
            &[],
            &[SessionCard {
                session: SESSION.into(),
                card: CARD.into(),
                approval: false,
                project: Some("demo".into()),
                task: None,
                title: "Harness asks you".into(),
                summary: None,
            }],
        )
        .unwrap();
    let open = |workbench| {
        let mut caps = vec![
            wire::PROJECTS_V1.into(),
            wire::app::INBOX_V1.into(),
            wire::SESSION_ACP_V1.into(),
        ];
        if workbench {
            caps.push(wire::app::ACP_WORKBENCH_V1.into());
        }
        let welcome = crate::app::dispatch::welcome(
            shared,
            wire::Hello {
                proto: wire::Proto {
                    major: wire::PROTO_MAJOR,
                    minor: wire::PROTO_MINOR,
                },
                caps,
                client: wire::ClientInfo {
                    kind: "test".into(),
                    version: "1".into(),
                },
            },
        );
        let mut subs = Subscriptions::new(shared);
        subs.set_negotiated_acp(&welcome);
        assert_eq!(subs.has_acp_workbench(), workbench);
        subs.open(SubOpen {
            topic: Topic::Projects,
            scope: None,
            since: None,
        })
        .unwrap();
        subs
    };
    let page = |subs: &Subscriptions<'_>, history, filter: Option<&str>| {
        let reply = crate::views::detail_for_client(
            shared,
            DetailGet {
                target: DetailRef::Inbox {
                    history,
                    project: Some("demo".into()),
                    filter: filter.map(str::to_owned),
                },
                page: None,
                etag: None,
            },
            subs.system_features(),
            subs.has_acp_workbench(),
            subs.activity_kind_to_omit(),
        )
        .unwrap();
        let Some(DetailBody::Inbox(page)) = reply.body else {
            panic!("expected Inbox page");
        };
        page.rows
    };
    let counts = |subs: &mut Subscriptions<'_>| {
        let Some(SubDelta::Projects { delta }) = receive(subs) else {
            panic!("expected project rows");
        };
        ack(subs, Topic::Projects, delta.cursor);
        delta.rows[0].inbox.unwrap()
    };

    // Populate the shared project cache with workbench counts first.
    let mut workbench = open(true);
    let pending = counts(&mut workbench);
    assert_eq!((pending.open, pending.unread), (2, 2));
    let mut legacy = open(false);
    let visible = page(&legacy, false, None);
    assert_eq!(
        visible.iter().map(|item| &item.id).collect::<Vec<_>>(),
        [&handoff.id]
    );
    let pending = counts(&mut legacy);
    assert_eq!((pending.open, pending.unread), (1, 1));
    assert!(page(&legacy, false, Some(CARD)).is_empty());
    // The ACP row sorts first. The single-row limit must still yield the ordinary handoff.
    let first = engine
        .store
        .inbox_items_excluding_card_prefix(
            InboxView::ToReview,
            Some("demo"),
            None,
            1,
            Some(crate::sessions::acp::QUESTION_PREFIX),
        )
        .unwrap();
    assert_eq!(first, [handoff]);
    let question = page(&workbench, false, Some(CARD)).pop().unwrap();
    assert_eq!(question.card.unwrap().id, CARD);

    crate::inbox_cards::answered(
        shared,
        &crate::sessions::Session {
            acp: None,
            id: SESSION.into(),
            role: "build",
            task: None,
            run: None,
            dir: None,
            session: None,
            transcript: None,
            ended: false,
            unreachable: false,
        },
        CARD,
        &[CardAnswer {
            options: vec![],
            text: Some(ANSWER.into()),
        }],
        false,
        &SessionCardAnswered {
            status: "answered".into(),
            accepted: Some(true),
            approval_host: None,
            approval_epoch: None,
        },
    )
    .unwrap();
    shared.publish();

    assert!(page(&legacy, true, None).is_empty());
    assert!(page(&legacy, true, Some(CARD)).is_empty());
    assert!(page(&workbench, false, Some(CARD)).is_empty());
    let mut history = page(&workbench, true, Some(CARD));
    assert_eq!(history.len(), 1);
    let resolved = history.pop().unwrap();
    assert_eq!(resolved.id, question.id);
    let outcome = resolved.outcome.unwrap();
    assert_eq!(outcome.resolution, InboxResolution::Answered);
    assert!(outcome.note.is_none());
    assert!(page(&workbench, true, Some(ANSWER)).is_empty());
    let resolved = counts(&mut workbench);
    assert_eq!((resolved.open, resolved.unread), (1, 2));
    assert!(
        receive(&mut legacy).is_none(),
        "hidden history must not advance legacy counts or changed revision"
    );
}

#[test]
fn agents_delta_includes_runner_status_and_persisted_quiet_since() {
    let fixture = Fixture::new();
    fixture.project();
    let id = fixture.named_task("Active", Some("demo"));
    let run = fixture.dispatch(&id);
    let (mut subs, SubDelta::Agents { delta }) = start(&fixture, Topic::Agents) else {
        panic!("expected agents");
    };
    assert_eq!(delta.rows[0].status, SessionStatus::Working);
    ack(&mut subs, Topic::Agents, delta.cursor);
    fixture
        .runner
        .set_status(run.session.as_ref().unwrap(), SessionStatus::Idle);
    fixture.apply(Op::Sync);
    let Some(SubDelta::Agents { delta }) = receive(&mut subs) else {
        panic!("expected idle run update");
    };
    assert_eq!(delta.rows[0].status, SessionStatus::Idle);
    assert!(delta.rows[0].run.quiet_since.is_some());
}

#[test]
fn usage_delta_observes_usage_without_a_new_event() {
    let fixture = Fixture::new();
    let (mut subs, SubDelta::Usage { delta }) = start(&fixture, Topic::Usage) else {
        panic!("expected usage");
    };
    assert_eq!(delta.rows[0].total.requests, 0);
    assert_eq!(delta.rows[0].total.input_requests, Some(0));
    let mut cursor = delta.cursor;
    for (model, billing, usd, requests) in [
        ("anthropic-api/claude-sonnet-4-6", "api", Some(0.02), 1),
        ("openai-codex/gpt-6.2-sol", "subscription", None, 2),
    ] {
        ack(&mut subs, Topic::Usage, cursor);
        let seq = fixture
            .apply(Op::UsageAdd {
                usage: Usage {
                    at: jiff::Timestamp::now(),
                    model: model.into(),
                    input: 100,
                    output: 20,
                    usd,
                    billing: Some(billing.into()),
                    ..Usage::default()
                },
            })
            .seq;
        assert_eq!(seq, 0);
        let Some(SubDelta::Usage { delta }) = receive(&mut subs) else {
            panic!("expected usage delta");
        };
        let total = &delta.rows[0].total;
        assert_eq!(
            (total.input, total.input_requests),
            (100 * requests, Some(requests))
        );
        assert_eq!(
            (total.output, total.output_requests),
            (20 * requests, Some(requests))
        );
        assert_eq!((total.cache_read, total.cache_read_requests), (0, Some(0)));
        assert_eq!(
            (total.cache_write, total.cache_write_requests),
            (0, Some(0))
        );
        assert_eq!(total.requests, requests);
        assert_eq!(total.estimate_missing_token_requests, requests);
        assert_eq!(total.estimated_requests, 0);
        assert_eq!(total.estimate_usd, None);
        assert!(total.estimate_sources.is_empty());
        assert_eq!((total.usd, total.priced_requests), (Some(0.02), 1));
        cursor = delta.cursor;
    }
}

#[test]
fn settings_delta_contains_parsed_config_listener_and_devices() {
    let fixture = Fixture::new();
    let (mut subs, SubDelta::Settings { delta }) = start(&fixture, Topic::Settings) else {
        panic!("expected settings");
    };
    assert!(delta.rows[0].listener.is_none());
    let observed_hostname = delta.rows[0].hostname.as_deref();
    let uname = rustix::system::uname();
    let expected_hostname = uname
        .nodename()
        .to_str()
        .ok()
        .filter(|name| !name.is_empty());
    assert_eq!(observed_hostname, expected_hostname);
    ack(&mut subs, Topic::Settings, delta.cursor);
    let devices = fixture.shared.devices();
    let device = devices.enrol_native("Native test", "test").unwrap();
    let bound = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = bound.local_addr().unwrap();
    let origins = ["http://localhost", "https://corral.example"];
    devices.set_listener(
        address,
        &origins.map(str::to_owned),
        Some("wss://corral.example"),
    );
    fs::write(
        fixture.shared.root().join(".corral-next/corral.toml"),
        "[limits]\nrunning = 7\n",
    )
    .unwrap();
    fixture.apply(Op::Sync);
    let Some(SubDelta::Settings { delta }) = receive(&mut subs) else {
        panic!("expected new settings");
    };
    let row = &delta.rows[0];
    assert_eq!(row.config["limits"]["running"].as_u64(), Some(7));
    assert_eq!(row.devices[0].id, device.id);
    let listener = row.listener.as_ref().unwrap();
    assert_eq!(listener.port, address.port());
    assert_eq!(listener.address, Some(address.to_string()));
    assert_eq!(listener.origins, origins);
}

#[test]
fn host_topic_needs_its_grant_and_serves_one_shared_snapshot() {
    let fixture = Fixture::new();
    let mut plain = Subscriptions::new(&fixture.shared);
    let open = SubOpen {
        topic: Topic::Host,
        scope: None,
        since: None,
    };
    assert!(plain.open(open.clone()).is_err());

    let mut subs = Subscriptions::new(&fixture.shared);
    subs.set_capabilities(&[corral_protocol::host::HOST_V1.into()]);
    subs.open(open).unwrap();
    let Some(SubDelta::Host { delta }) = receive(&mut subs) else {
        panic!("expected a host page");
    };
    assert_eq!(delta.rows.len(), 1);
    assert_eq!(
        delta.rows[0].interval_ms,
        corral_protocol::host::HOST_INTERVAL_MS
    );
    let root = fixture.shared.root();
    let (a, b) = (
        fixture.shared.host.latest(root),
        fixture.shared.host.latest(root),
    );
    assert!(Arc::ptr_eq(&a, &b), "subscribers share one sampler");
    fixture.shared.stop();
}
