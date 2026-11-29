use super::*;

#[test]
fn reopening_a_mention_search_rechecks_the_same_query() {
    use corral_protocol::detail::SessionFileSearch;

    let runtime = nsh_core::element::Runtime::default();
    let _entered = runtime.enter();
    let feed = signal(Feed::default());
    let mut app = AppState::new();
    app.ready = true;
    let target = DetailRef::SessionFileSearch {
        id: "B-1".into(),
        query: "foo".into(),
        limit: 8,
    };
    let request = DetailGet {
        target: target.clone(),
        etag: None,
        page: None,
    };
    let reply = |app: &mut AppState, (_, params, tag): Outgoing, paths: Vec<String>| {
        app.detail_reply(
            feed,
            tag,
            params,
            Ok(value(DetailReply {
                etag: "files".into(),
                as_of: "now".into(),
                seq: 1,
                next: None,
                body: Some(DetailBody::SessionFileSearch(SessionFileSearch {
                    paths,
                    truncated: false,
                })),
            })),
        )
        .unwrap();
    };
    app.watch_detail(feed, target.clone(), true);
    let mut first = app.detail_request(feed, "empty".into(), request.clone());
    reply(&mut app, first.remove(0), vec![]);
    assert!(feed.with_untracked(|f| f.detail(&target).is_some()));
    assert!(
        app.detail_request(feed, "duplicate".into(), request.clone())
            .is_empty()
    );
    app.watch_detail(feed, target.clone(), false);
    assert!(feed.with_untracked(|f| f.detail(&target).is_none()));

    // Reopen the exact same query. If it is closed and reopened again while loading,
    // wait for (but do not publish) that obsolete reply before searching again.
    app.watch_detail(feed, target.clone(), true);
    let mut second = app.detail_request(feed, "old".into(), request.clone());
    app.watch_detail(feed, target.clone(), false);
    app.watch_detail(feed, target.clone(), true);
    assert!(
        app.detail_request(feed, "overlap".into(), request.clone())
            .is_empty()
    );
    reply(&mut app, second.remove(0), vec![]);
    assert!(feed.with_untracked(|f| f.detail(&target).is_none()));
    let mut latest = app.detail_request(feed, "fresh".into(), request);
    reply(&mut app, latest.remove(0), vec!["src/foo.rs".into()]);
    assert!(feed.with_untracked(|f| matches!(
        f.detail(&target).and_then(DetailCache::body),
        Some(DetailBody::SessionFileSearch(search)) if search.paths == ["src/foo.rs"]
    )));
}

#[test]
fn aggregate_retention_plateaus_without_evicting_readers_or_unresolved_sends() {
    let runtime = nsh_core::element::Runtime::default();
    let _entered = runtime.enter();
    let feed = signal(Feed::default());
    let mut app = AppState::new();
    app.ready = true;
    app.session_scopes.insert("session".into(), 1);
    let mut outbox = Outbox::load("retention-pins", "device").unwrap();
    outbox
        .update(|saved| {
            saved.messages.insert(
                "pending-send".into(),
                outbox::Message {
                    request: SessionSend {
                        id: "pending".into(),
                        cmd_id: "pending-send".into(),
                        text: "not answered yet".into(),
                        policy: corral_protocol::session_state::SendPolicy::Steer,
                        to: None,
                        typed_at: None,
                        attachments: Vec::new(),
                        profile: None,
                    },
                    attempted: true,
                },
            );
        })
        .unwrap();
    app.outbox = Some(outbox);
    let selected = DetailRef::Plan {
        id: "selected".into(),
    };
    app.watch_detail(feed, selected.clone(), true);
    app.detail_request(
        feed,
        "plan-read".into(),
        DetailGet {
            target: selected.clone(),
            etag: None,
            page: None,
        },
    );
    let history = DetailRef::Session {
        id: "session".into(),
    };
    let mut outgoing = app.detail_request(
        feed,
        "history-read".into(),
        DetailGet {
            target: history.clone(),
            etag: None,
            page: None,
        },
    );
    let (_, params, tag) = outgoing.remove(0);
    let item_message = |token: &str| SessionMessage {
        id: "message".into(),
        author: "assistant".into(),
        at: None,
        items: vec![
            SessionItem::Text {
                text: "preview".into(),
            },
            SessionItem::Continuation {
                token: token.into(),
                bytes: 100,
            },
        ],
        model: None,
        stop_reason: None,
        usage: None,
        input: None,
        attachments: vec![],
    };
    let body = DetailBody::Session(SessionPage {
        id: "session".into(),
        role: "worker".into(),
        task: None,
        run: None,
        machine: None,
        messages: vec![item_message("item")],
        older: Some("older-cursor".into()),
        replyable: false,
        reply_refusal: None,
        host: Default::default(),
    });
    app.detail_reply(
        feed,
        tag,
        params,
        Ok(value(DetailReply {
            etag: "old-page".into(),
            as_of: "now".into(),
            seq: 1,
            next: Some("older-cursor".into()),
            body: Some(body),
        })),
    )
    .unwrap();
    let history_key = detail_key(&history);
    feed.with_untracked(|feed| {
        let detail = &feed.details[&history_key];
        let payload = bytes(&detail.pages) + bytes(&detail.merged);
        assert!(app.retained.entries[&Key::Detail(history_key.clone())].1 >= payload);
    });
    feed.update(|feed| {
        for scope in ["session", "pending"] {
            feed.live.insert(Id::new(scope), Default::default());
        }
        feed.items
            .insert("item".into(), ItemFetch::Failed("retained".into()));
    });
    app.touch_session(feed, "session");
    app.touch_session(feed, "pending");
    app.touch_item(feed, "session", "item");
    for index in 0..MAX_ENTRIES * 2 {
        let scope = format!("closed-{index}");
        feed.update(|feed| {
            feed.live.insert(Id::from(&scope), Default::default());
            feed.topics.insert(
                topic_key(Topic::Session, Some(&scope)),
                TopicState::default(),
            );
        });
        app.touch_session(feed, &scope);
        app.trim_retained(feed);
        assert!(app.retained.entries.len() <= MAX_ENTRIES);
    }
    feed.with_untracked(|feed| {
        assert!(feed.live.contains_key("session"));
        assert!(
            feed.live.contains_key("pending"),
            "a session with an unanswered send is kept"
        );
        assert!(!feed.live.contains_key("closed-0"));
        assert!(
            !feed
                .topics
                .contains_key(&topic_key(Topic::Session, Some("closed-0")))
        );
        assert!(feed.details.contains_key(&detail_key(&selected)));
        assert!(feed.details.contains_key(&history_key));
        assert!(feed.items.contains_key("item"));
    });
    let (oldest, next_oldest) = {
        let mut inactive = feed.with_untracked(|feed| {
            app.retained
                .entries
                .iter()
                .filter(|(key, _)| !app.retained_pinned(key, feed))
                .map(|(key, (stamp, _))| (*stamp, key.clone()))
                .collect::<Vec<_>>()
        });
        inactive.sort_unstable_by_key(|(stamp, _)| *stamp);
        (inactive[0].1.clone(), inactive[1].1.clone())
    };
    app.retained.touch(oldest.clone(), 1);
    app.retained.touch(Key::Session("newest".into()), 1);
    app.trim_retained(feed);
    assert!(app.retained.entries.contains_key(&oldest));
    assert!(!app.retained.entries.contains_key(&next_oldest));
    // A byte-heavy inactive entry consumes the same budget as every other cache kind.
    let last_scope = format!("closed-{}", MAX_ENTRIES * 2 - 1);
    app.retained
        .touch(Key::Session(last_scope.clone()), MAX_BYTES + 1);
    app.trim_retained(feed);
    assert!(
        app.retained
            .entries
            .values()
            .map(|(_, size)| size)
            .sum::<usize>()
            <= MAX_BYTES
    );
    assert!(feed.with_untracked(|feed| !feed.live.contains_key(last_scope.as_str())));
    // An expanded child item can exceed the entire inactive cache budget. The parent
    // watch alone is insufficient; keep the assembly only while the child view is mounted.
    let child = DetailRef::Session {
        id: "session/child/reader".into(),
    };
    let token = "large-child-item";
    // The child page actually references its expansion. A mounted view must not
    // pin unrelated tokens from pages it has already scrolled past.
    feed.update(|feed| {
        let mut cache = feed.details[&history_key].clone();
        cache.target = child.clone();
        if let Some(DetailBody::Session(page)) = &mut cache.merged {
            page.id = "session/child/reader".into();
            page.messages = vec![item_message(token)];
        }
        feed.details.insert(detail_key(&child), cache);
        feed.items.insert(token.into(), ItemFetch::Loading);
    });
    app.watch_detail(feed, child.clone(), true);
    app.touch_item(feed, "session/child/reader", token);
    app.retained.touch(Key::Item(token.into()), MAX_BYTES + 1);
    app.trim_retained(feed);
    assert!(feed.with_untracked(|feed| feed.items.contains_key(token)));
    app.watch_detail(feed, child, false);
    app.trim_retained(feed);
    assert!(feed.with_untracked(|feed| !feed.items.contains_key(token)));
    let older = app.detail_request(
        feed,
        "older-read".into(),
        DetailGet {
            target: history,
            etag: None,
            page: Some("older-cursor".into()),
        },
    );
    assert_eq!(older.len(), 1);
    app.disconnected(feed);
    app.ready = true;
    let refreshed = app.refresh_details(feed);
    assert!(refreshed.iter().any(|(_, request, _)| {
        request["kind"] == "session" && request["page"].is_null() && request["etag"] == "old-page"
    }));
}
