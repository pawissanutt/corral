use super::*;
use corral_engine::events::NewEvent;
use corral_protocol::{app, detail};
use serde::Deserialize;

// The minimal part of the published client's strict decoder affected by the new kind.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum LegacyKind {
    Created,
    Landed,
}

fn legacy_kinds(events: &Value) -> Vec<LegacyKind> {
    events
        .as_array()
        .unwrap()
        .iter()
        .map(|event| serde_json::from_value(event["kind"].clone()).unwrap())
        .collect()
}

#[test]
fn landing_activity_is_safe_for_a_legacy_consumer() {
    let fixture = Fixture::new();
    let engine = fixture.shared.engine().unwrap();
    let task = engine
        .apply(
            Op::New {
                task: NewTask {
                    title: "Landing fixture".into(),
                    ..Default::default()
                },
            },
            false,
        )
        .unwrap()
        .task
        .unwrap();
    engine
        .store
        .transaction(|store| {
            for kind in [EventKind::Landing, EventKind::Landed] {
                store.append_event(&NewEvent {
                    task: Some(task.id.clone()),
                    run: None,
                    kind,
                    actor: Actor::Owner,
                    detail: Value::Null,
                })?;
            }
            Ok(())
        })
        .unwrap();
    let socket = fixture.unix_server();
    let mut legacy = Client::connect_with(&socket, vec![app::CHANGES_V1.into()]);
    let query = app::ChangesQuery {
        before: None,
        after: None,
        limit: 2,
    };
    let old = legacy.call(app::CHANGES_PAGE, &query).unwrap();
    assert_eq!(
        legacy_kinds(&old["events"]),
        [LegacyKind::Landed, LegacyKind::Created]
    );
    assert_eq!(
        (
            old["head"].as_u64(),
            old["total"].as_u64(),
            old["unseen"].as_u64()
        ),
        (Some(3), Some(2), Some(2))
    );
    assert!(old["older"].is_null());
    for target in [
        detail::DetailRef::Task { id: task.id },
        detail::DetailRef::Timeline {
            from: "2000-01-01T00:00:00Z".into(),
            to: "2100-01-01T00:00:00Z".into(),
            by: detail::TimelineBy::Task,
        },
    ] {
        let reply = legacy
            .call(
                app::DETAIL_GET,
                detail::DetailGet {
                    target,
                    page: None,
                    etag: None,
                },
            )
            .unwrap();
        assert_eq!(
            legacy_kinds(&reply["body"]["body"]["events"]),
            [LegacyKind::Created, LegacyKind::Landed]
        );
    }
    let _: wire::Pong = legacy.ok(wire::PING, wire::Ping {});

    let (mut modern, welcome) = Client::connect_welcome(
        &socket,
        vec![app::CHANGES_V1.into(), app::ACTIVITY_LANDING_V1.into()],
    );
    assert!(
        welcome
            .caps
            .iter()
            .any(|cap| cap == app::ACTIVITY_LANDING_V1)
    );
    let page: app::ChangesPage = modern.ok(app::CHANGES_PAGE, &query);
    assert_eq!(
        page.events.iter().map(|e| e.kind).collect::<Vec<_>>(),
        [EventKind::Landed, EventKind::Landing]
    );
    assert_eq!((page.older, page.total), (Some(2), Some(3)));
}
