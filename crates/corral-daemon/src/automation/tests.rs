use super::*;
use corral_engine::{
    config::automation::{AgentSpec, Interval, Rule},
    events::NewEvent,
};
use corral_types::Actor;

struct Fixture {
    dir: tempfile::TempDir,
    store: Store,
    config: Config,
}

impl Fixture {
    fn new(cron: Option<&str>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("test.db")).unwrap();
        let mut config = Config::default();
        config.automation.agents.insert(
            "agent".into(),
            AgentSpec {
                profile: "pi".into(),
                instructions: "private policy".into(),
            },
        );
        config.automation.rules.insert(
            "rule".into(),
            Rule {
                enabled: true,
                agent: "agent".into(),
                event: cron.is_none().then(|| "blocked".into()),
                cron: cron.map(str::to_owned),
                interval: None,
            },
        );
        Self { dir, store, config }
    }

    fn tick(
        &self,
        minute: i64,
        mut send: impl FnMut(&str, &str, Option<&str>, &str, &str) -> Delivery,
    ) -> bool {
        pass(
            &fence(self.dir.path()).unwrap(),
            &self.store,
            &self.config,
            None,
            || Timestamp::from_second(minute * 60).unwrap(),
            &mut send,
        )
        .unwrap()
    }

    fn record(&self) -> Record {
        record(&self.dir.path().join("automation/rule.json"))
            .unwrap()
            .unwrap()
    }

    fn event(&self, kind: EventKind) -> u64 {
        self.store
            .transaction(|store| {
                store.append_event_at(
                    &NewEvent {
                        task: None,
                        run: None,
                        kind,
                        actor: Actor::Agent,
                        detail: json!({"message": "🦀\\\"".repeat(1024)}),
                    },
                    Timestamp::from_second(0).unwrap(),
                )
            })
            .unwrap()
            .seq
    }
}

fn forbidden(_: &str, _: &str, _: Option<&str>, _: &str, _: &str) -> Delivery {
    panic!("unexpected send")
}

const ACP_PI_OVERRIDE: &str = "\n[harnesses.pi]\nacp_argv = ['not-an-installed-provider']\n";

#[test]
fn config_save_refuses_acp_override_and_on_disk_override_cannot_deliver() {
    use corral_protocol::subscription::Topic;

    use crate::{assistant::automation as chat, config as saved, views::Rows};

    let f = crate::tests::Fixture::new();
    let mut document = saved::get(f.shared()).unwrap();
    document.toml.push_str(
        "\n[automation.agents.agent]\nprofile = 'pi'\ninstructions = 'synthetic private policy'\n\
         [automation.rules.rule]\nagent = 'agent'\nevent = 'blocked'\nenabled = true\n",
    );
    let eligible = saved::put(f.shared(), document).unwrap();
    let mut unsupported = eligible.clone();
    unsupported.toml.push_str(ACP_PI_OVERRIDE);
    let refusal = saved::put(f.shared(), unsupported.clone()).unwrap_err();
    let problems = refusal
        .downcast_ref::<corral_engine::Refusal>()
        .unwrap()
        .problems
        .as_ref()
        .unwrap();
    assert_eq!(problems.len(), 1);
    assert_eq!(
        problems[0].key.as_deref(),
        Some("automation.agents.agent.profile")
    );
    let reason = &problems[0].message;
    assert!(reason.starts_with("ACP automation disabled: "));
    assert_eq!(saved::get(f.shared()).unwrap(), eligible);

    // Simulate an out-of-band edit to a previously enabled rule. A direct
    // delivery attempt must refuse before allocating a chat or sending input.
    let state_dir = f.root().join(crate::STATE_DIR);
    fs::write(state_dir.join("corral.toml"), unsupported.toml).unwrap();
    let settings = f
        .shared()
        .row_cache
        .get(f.shared(), Topic::Settings)
        .unwrap();
    let Rows::Settings(rows) = settings.as_ref() else {
        panic!("expected Settings snapshot");
    };
    let health = &rows[0].automations[0];
    assert_eq!(health.rule, "rule");
    assert_eq!(health.outcome.as_deref(), Some("blocked"));
    assert_eq!(health.error.as_ref(), Some(reason));
    let lock = fence(&state_dir).unwrap();
    let error = chat::deliver(
        f.shared(),
        "rule",
        "invalid-policy",
        None,
        "dummy-id",
        "synthetic trigger",
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains(reason), "{error}");
    assert!(!error.contains("synthetic"), "{error}");
    assert!(chat::allocated_chat(f.shared(), "rule").unwrap().is_none());
    assert!(!fs::read_dir(&lock.dir).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".admit-")
    }));
}

#[test]
fn unchecked_acp_override_cannot_stage_or_fire_and_does_not_replace_an_unknown_claim() {
    let f = Fixture::new(None);
    assert!(!f.tick(0, forbidden));
    let unknown = f.event(EventKind::Blocked);
    assert!(f.tick(1, |_, _, _, _, _| Delivery {
        outcome: "delivery unknown".into(),
        error: Some("no definitive acknowledgement".into()),
        chat: None,
    }));
    let path = f.dir.path().join("automation/rule.json");
    let before = fs::read(&path).unwrap();
    assert_eq!(f.record().claim, Some(format!("event:{unknown}")));
    let next = f.event(EventKind::Blocked);

    // Bypass validation as Settings does while inspecting a hand-edited file.
    let mut config = f.config.clone();
    config.harnesses.insert(
        "pi".into(),
        Config::parse(ACP_PI_OVERRIDE).unwrap().harnesses["pi"].clone(),
    );
    let sentinel = "synthetic private policy";
    config
        .automation
        .agents
        .get_mut("agent")
        .unwrap()
        .instructions = sentinel.repeat(1024);
    let lock = fence(f.dir.path()).unwrap();
    let now = Timestamp::from_second(120).unwrap();
    let error = stage(&lock, [0; 32], [1; 32], &config, next, now).unwrap_err();
    let reason = error.to_string();
    assert!(reason.starts_with("ACP automation disabled: "), "{reason}");
    assert!(!reason.contains(sentinel));
    assert!(!lock.dir.join(".activation-pending").exists());
    // A would-be delivery (including any prompt or admission grant) is unreachable.
    let error = pass(&lock, &f.store, &config, None, || now, &mut forbidden).unwrap_err();
    assert_eq!(error.to_string(), reason);
    let status = &health(f.dir.path(), &config, None, now).unwrap()["rule"];
    assert_eq!(status.outcome.as_deref(), Some("blocked"));
    assert_eq!(status.error.as_deref(), Some(reason.as_str()));
    assert!(status.last_at.is_none() && status.chat.is_none());
    assert_eq!(fs::read(&path).unwrap(), before);
    drop(lock);

    // Reopen the store and restore eligible Pi. The existing unknown isn't a
    // new activation, and only a new blocked event can be sent.
    let f = Fixture {
        store: Store::open(&f.dir.path().join("test.db")).unwrap(),
        ..f
    };
    assert_eq!(
        health(f.dir.path(), &f.config, None, now).unwrap()["rule"]
            .outcome
            .as_deref(),
        Some("delivery unknown")
    );
    let mut sent = Vec::new();
    assert!(f.tick(2, |_, _, _, _, text| {
        sent.push(
            serde_json::from_str::<serde_json::Value>(text).unwrap()["seq"]
                .as_u64()
                .unwrap(),
        );
        assert!(text.len() <= 2048);
        assert!(!text.contains("private policy"));
        Delivery {
            outcome: "sent".into(),
            error: None,
            chat: None,
        }
    }));
    assert_eq!(sent, [next]);
    assert!(!f.tick(3, forbidden));
}

#[test]
fn claim_precedes_delivery_and_restart_never_retries() {
    let f = Fixture::new(None);
    f.event(EventKind::Blocked);
    assert!(!f.tick(0, forbidden));
    let seq = f.event(EventKind::Blocked);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        f.tick(1, |rule, profile, prior, _, text| {
            assert_eq!((rule, prior), ("rule", None));
            assert_eq!(profile, effective(&f.config, "rule").unwrap());
            assert_eq!(f.record().claim, Some(format!("event:{seq}")));
            assert_eq!(f.record().cursor, seq);
            assert!(!text.contains("private policy"));
            assert!(text.len() <= 2048);
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(text).unwrap()["seq"],
                seq
            );
            std::panic::panic_any(42_u8);
        })
    }));
    assert_eq!(result.unwrap_err().downcast_ref::<u8>(), Some(&42));
    assert!(!f.tick(2, forbidden));
    assert_eq!(
        health(f.dir.path(), &f.config, None, Timestamp::UNIX_EPOCH).unwrap()["rule"]
            .outcome
            .as_deref(),
        Some("delivery unknown")
    );
}

#[test]
fn failed_attempt_and_skips_survive_rollback() {
    let f = Fixture::new(None);
    assert!(!f.tick(0, forbidden));
    f.event(EventKind::Created);
    let first = f.event(EventKind::Blocked);
    let second = f.event(EventKind::Blocked);
    assert!(f.tick(5, |_, _, _, _, _| Delivery {
        outcome: "failed".into(),
        error: Some("offline".into()),
        chat: None
    }));
    assert!(!f.tick(5, forbidden));
    let r = f.record();
    assert_eq!(r.claim, Some(format!("event:{first}")));
    assert_eq!(r.last_skip, Some(format!("event:{second}")));
    f.event(EventKind::Blocked);
    assert!(f.tick(4, forbidden));
    let statuses = health(f.dir.path(), &f.config, None, Timestamp::UNIX_EPOCH).unwrap();
    let status = &statuses["rule"];
    assert_eq!(
        status.outcome.as_deref(),
        Some("failed · 2 rate-limited matches")
    );
    assert_eq!(status.error.as_deref(), Some("offline"));
    let r = f.record();
    assert_eq!(r.skipped, 2);
    assert_eq!(r.health.error.as_deref(), Some("offline"));
    assert!(!f.tick(6, forbidden));
}

#[test]
fn cron_misses_downtime_and_rebaselines_on_changes() {
    let mut f = Fixture::new(Some("*/2 * * * *"));
    assert!(!f.tick(0, forbidden));
    assert!(!f.tick(3, forbidden));
    assert!(f.tick(4, |_, _, _, _, text| {
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(text).unwrap()["utc_minute"],
            4
        );
        Delivery {
            outcome: "sent".into(),
            chat: Some("1".into()),
            error: None,
        }
    }));
    assert!(!f.tick(4, forbidden));
    assert!(!f.tick(2, forbidden));
    f.config.automation.rules.get_mut("rule").unwrap().enabled = false;
    assert!(!f.tick(5, forbidden));
    assert!(!f.tick(6, forbidden));
    f.config.automation.rules.get_mut("rule").unwrap().enabled = true;
    assert!(!f.tick(8, forbidden));
    assert!(!f.tick(8, forbidden));
    f.config
        .automation
        .agents
        .get_mut("agent")
        .unwrap()
        .instructions
        .push('!');
    assert!(!f.tick(10, forbidden));
    assert_eq!(f.record().claim.as_deref(), Some("cron:4"));
    f.config.automation.rules.clear();
    assert!(f.tick(11, forbidden));
    assert!(!f.dir.path().join("automation/rule.json").exists());
}

#[test]
fn anchored_interval_matches_the_preview_without_daily_wakes_or_catch_up() {
    let mut f = Fixture::new(Some("0 9 * * *"));
    let rule = f.config.automation.rules.get_mut("rule").unwrap();
    rule.cron = None;
    rule.interval = Some(Interval {
        every_hours: 48,
        anchor: "2026-02-25T09:00:00Z".into(),
    });
    let at = |utc: &str| utc.parse::<Timestamp>().unwrap();
    let minute = |utc| at(utc).as_second().div_euclid(60);
    let next = |f: &Fixture, utc, digest| {
        health(f.dir.path(), &f.config, digest, at(utc)).unwrap()["rule"]
            .next_run_utc
            .clone()
    };
    assert!(!f.tick(minute("2026-02-23T08:59:00Z"), forbidden));
    assert!(!f.tick(minute("2026-02-23T09:00:00Z"), forbidden)); // not before anchor
    for (before, slot, outcome) in [
        ("2026-02-24T09:00:00Z", "2026-02-25T09:00:00Z", "sent"),
        ("2026-02-26T09:00:00Z", "2026-02-27T09:00:00Z", "skipped"),
        ("2026-02-28T09:00:00Z", "2026-03-01T09:00:00Z", "sent"),
    ] {
        assert!(!f.tick(minute(before), forbidden));
        assert_eq!(next(&f, before, None).as_deref(), Some(slot));
        assert!(f.tick(minute(slot), |_, _, _, _, text| {
            let data: serde_json::Value = serde_json::from_str(text).unwrap();
            assert_eq!(data["trigger"], "interval");
            assert_eq!(data["utc_minute"], minute(slot));
            assert_eq!(
                f.record().claim.as_deref(),
                Some(format!("interval:{}", minute(slot)).as_str())
            );
            Delivery {
                outcome: outcome.into(),
                error: (outcome == "skipped").then(|| "waiting for owner".into()),
                chat: None,
            }
        }));
        f.store = Store::open(&f.dir.path().join("test.db")).unwrap();
        assert!(!f.tick(minute(slot), forbidden));
    }
    // No daemon pass during the March 3 slot; restarting just after it does not replay it.
    assert!(!f.tick(minute("2026-03-03T09:01:00Z"), forbidden));
    // Once observed as elapsed, the slot stays spent even on clock rollback.
    assert!(!f.tick(minute("2026-03-03T09:00:00Z"), forbidden));
    assert_eq!(
        next(&f, "2026-03-03T08:59:00Z", None).as_deref(),
        Some("2026-03-05T09:00:00Z")
    );

    let lock = fence(f.dir.path()).unwrap();
    let now = at("2026-03-05T09:00:00Z");
    let before = at("2026-03-05T08:59:00Z");
    f.config.automation.rules.get_mut("rule").unwrap().enabled = false;
    stage(&lock, [0; 32], [1; 32], &f.config, 0, before).unwrap();
    let paused = activation::load(&lock, [1; 32]).unwrap().unwrap();
    assert!(next(&f, "2026-03-05T09:00:00Z", Some([1; 32])).is_none());
    assert!(
        !pass(
            &lock,
            &f.store,
            &f.config,
            Some(&paused),
            || now,
            &mut forbidden
        )
        .unwrap()
    );
    // Re-enable after a rollback; observing the disabled slot consumed it.
    f.config.automation.rules.get_mut("rule").unwrap().enabled = true;
    stage(&lock, [1; 32], [2; 32], &f.config, 0, before).unwrap();
    assert_eq!(
        saved_activation_minutes(f.dir.path(), [2; 32]).unwrap()["rule"],
        now.as_second().div_euclid(60)
    );
    assert_eq!(
        next(&f, "2026-03-05T08:59:00Z", Some([2; 32])).as_deref(),
        Some("2026-03-07T09:00:00Z")
    );
    let manifest = activation::load(&lock, [2; 32]).unwrap().unwrap();
    assert!(
        !pass(
            &lock,
            &f.store,
            &f.config,
            Some(&manifest),
            || now,
            &mut forbidden
        )
        .unwrap()
    );
    assert!(
        pass(
            &lock,
            &f.store,
            &f.config,
            Some(&manifest),
            || at("2026-03-07T09:00:00Z"),
            &mut |_, _, _, _, _| Delivery {
                outcome: "sent".into(),
                error: None,
                chat: None,
            }
        )
        .unwrap()
    );
}

#[test]
fn slow_delivery_does_not_claim_an_expired_cron_minute_for_the_next_rule() {
    let mut f = Fixture::new(Some("1 * * * *"));
    f.config
        .automation
        .rules
        .insert("earlier".into(), f.config.automation.rules["rule"].clone());
    f.tick(0, forbidden);
    let seconds = std::cell::Cell::new(60);
    pass(
        &fence(f.dir.path()).unwrap(),
        &f.store,
        &f.config,
        None,
        || Timestamp::from_second(seconds.get()).unwrap(),
        &mut |id, _, _, _, _| {
            assert_eq!(id, "earlier");
            seconds.set(120);
            Delivery {
                outcome: "sent".into(),
                chat: None,
                error: None,
            }
        },
    )
    .unwrap();
    assert!(f.record().claim.is_none());
}

#[test]
fn event_pages_advance_in_sequence_order() {
    let f = Fixture::new(None);
    assert!(!f.tick(0, forbidden));
    f.store
        .transaction(|store| {
            for _ in 0..128 {
                store.append_event(&NewEvent {
                    task: None,
                    run: None,
                    kind: EventKind::Created,
                    actor: Actor::Owner,
                    detail: json!(null),
                })?;
            }
            Ok(())
        })
        .unwrap();
    let blocked = f.event(EventKind::Blocked);
    assert!(!f.tick(1, forbidden));
    assert_eq!(f.record().cursor, blocked - 1);
    assert!(f.tick(1, |_, _, _, _, _| Delivery {
        outcome: "skipped".into(),
        error: Some("busy".into()),
        chat: None
    }));
    assert_eq!(f.record().health.outcome.as_deref(), Some("skipped"));
}

#[test]
fn save_activation_and_rapid_pause_preserve_only_post_save_events() {
    let mut f = Fixture::new(None);
    let before = f.event(EventKind::Blocked);
    let now = Timestamp::from_second(60).unwrap();
    let lock = fence(f.dir.path()).unwrap();
    stage(&lock, [0; 32], [1; 32], &f.config, before, now).unwrap();
    let first = f.event(EventKind::Blocked);
    // An unrelated save before the first pass must carry the old watermark.
    stage(&lock, [1; 32], [3; 32], &f.config, first, now).unwrap();
    let manifest = activation::load(&lock, [3; 32]).unwrap().unwrap();
    let mut sent = Vec::new();
    let mut collect = |_: &str, _: &str, _: Option<&str>, _: &str, text: &str| {
        sent.push(
            serde_json::from_str::<serde_json::Value>(text).unwrap()["seq"]
                .as_u64()
                .unwrap(),
        );
        Delivery {
            outcome: "sent".into(),
            error: None,
            chat: None,
        }
    };
    assert!(
        pass(
            &lock,
            &f.store,
            &f.config,
            Some(&manifest),
            || now,
            &mut collect
        )
        .unwrap()
    );

    let now = Timestamp::from_second(120).unwrap();
    f.config.automation.rules.get_mut("rule").unwrap().enabled = false;
    stage(&lock, [3; 32], [2; 32], &f.config, first, now).unwrap();
    let paused = f.event(EventKind::Blocked);
    f.config.automation.rules.get_mut("rule").unwrap().enabled = true;
    stage(&lock, [2; 32], [1; 32], &f.config, paused, now).unwrap();
    let resumed = f.event(EventKind::Blocked);
    let manifest = activation::load(&lock, [1; 32]).unwrap().unwrap();
    assert!(
        pass(
            &lock,
            &f.store,
            &f.config,
            Some(&manifest),
            || now,
            &mut collect
        )
        .unwrap()
    );
    assert_eq!(sent, [first, resumed]);
}

#[test]
fn unpublished_candidate_does_not_replace_live_activation() {
    let f = Fixture::new(None);
    let now = Timestamp::from_second(60).unwrap();
    let lock = fence(f.dir.path()).unwrap();
    stage(&lock, [0; 32], [1; 32], &f.config, 0, now).unwrap();
    let original = activation::load(&lock, [1; 32]).unwrap().unwrap();
    stage(&lock, [1; 32], [2; 32], &f.config, 5, now).unwrap();
    let recovered = activation::load(&lock, [1; 32]).unwrap().unwrap();
    assert_eq!(
        original.rules["rule"].generation,
        recovered.rules["rule"].generation
    );
    assert_eq!(recovered.rules["rule"].cursor, 0);
    assert!(activation::load(&lock, [2; 32]).unwrap().is_none());
}
