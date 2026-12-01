use std::path::Path;

use super::*;

fn main(text: &str) -> ConfigFile {
    ConfigFile {
        name: "corral.toml".into(),
        text: text.into(),
    }
}

fn fragment(text: &str) -> ConfigFile {
    ConfigFile {
        name: "config/sidebar.toml".into(),
        text: text.into(),
    }
}

fn set(edits: Vec<ChangeEdit>) -> ChangeSet {
    ChangeSet {
        version: CHANGE_SET_VERSION,
        edits,
    }
}

fn running(value: Option<usize>) -> ChangeEdit {
    ChangeEdit::LimitsRunning { value }
}

fn agent(id: &str, profile: &str, instructions: &str) -> ChangeEdit {
    ChangeEdit::CreateAgent {
        id: id.into(),
        profile: profile.into(),
        instructions: instructions.into(),
    }
}

fn rule(agent: &str, trigger: AutomationTrigger) -> ChangeEdit {
    ChangeEdit::CreateRule {
        id: "new-rule".into(),
        agent: agent.into(),
        enabled: true,
        trigger,
    }
}

fn interval(every_hours: u32, anchor: &str) -> AutomationTrigger {
    AutomationTrigger::UtcInterval {
        every_hours,
        anchor: anchor.into(),
    }
}

fn root() -> &'static Path {
    Path::new(".")
}

#[test]
fn mixed_proposal_changes_only_the_running_fragment_and_reviews_the_full_new_payload() {
    let original =
        "# untouched\r\n[ limits ]  # table\r\n\"running\" \t= 0x06   # preserve\r\n# EOF";
    let files = [
        main(
            "[projects.demo]\npath = '.'\n[extensions.facts]\nfacts = 'private-provider-command'\n[profiles.'Night Shift/Pi']\nharness = 'pi'\n",
        ),
        fragment(original),
    ];
    let instructions =
        "Inspect the queue.\n\tSay \"why\" before proposing anything.\n[[literal text]]\n";
    let cron = AutomationTrigger::UtcCron {
        expression: "0 */2 * * *".into(),
    };
    let (change, preview) = build(
        root(),
        &files,
        &set(vec![
            // Proposal order is independent of dependencies.
            rule("new-agent", cron.clone()),
            running(Some(2)),
            agent("new-agent", "Night Shift/Pi", instructions),
        ]),
    )
    .unwrap();
    assert_eq!(change.name, files[1].name);
    let candidate = set::apply_changes(&files, &[change]).unwrap();
    assert_eq!(candidate[0], files[0]);
    assert!(
        candidate[1]
            .text
            .starts_with(&original.replace("0x06", "2"))
    );
    let config = Config::check_files(root(), &candidate).unwrap();
    assert_eq!(config.limits.running, 2);
    assert_eq!(
        config.automation.agents["new-agent"].instructions,
        instructions
    );
    assert_eq!(
        config.automation.rules["new-rule"].cron.as_deref(),
        Some("0 */2 * * *")
    );
    assert_eq!(
        preview.diff,
        vec![
            ChangeDiff::CreateRule {
                field: ChangeField::AutomationRules,
                id: "new-rule".into(),
                agent: "new-agent".into(),
                enabled: true,
                trigger: cron,
                next_run_utc: None,
            },
            ChangeDiff::LimitsRunning {
                field: ChangeField::LimitsRunning,
                before: RunningValue::Explicit { value: 6 },
                after: RunningValue::Explicit { value: 2 },
            },
            ChangeDiff::CreateAgent {
                field: ChangeField::AutomationAgents,
                id: "new-agent".into(),
                profile: "Night Shift/Pi".into(),
                instructions: instructions.into(),
            },
        ]
    );
    assert_eq!(
        preview.effects,
        ChangeEffects {
            running_limit_before: 6,
            running_limit_after: 2,
            automation_may_schedule_after_save: true,
            automation_historical_catch_up: false,
            instruction_scope_enforced: false,
            sync_nudged_after_save: true,
            existing_facts_providers_may_run_after_save: true,
        }
    );
    let wire = serde_json::to_string(&preview).unwrap();
    assert!(!wire.contains("private-provider-command"));
}

#[test]
fn interval_candidate_preserves_bytes_and_estimates_only_enabled_rules_for_owner_review() {
    let scratch = tempfile::tempdir().unwrap();
    let original = "# preserve existing bytes\r\n[limits]\r\nrunning = 2 # EOF";
    let trigger = interval(48, "2026-02-27T09:00:00Z");
    let (change, preview) = build(
        scratch.path(),
        &[main(original)],
        &set(vec![
            agent("a", "pi", "inspect"),
            rule("a", trigger.clone()),
            ChangeEdit::CreateRule {
                id: "disabled".into(),
                agent: "a".into(),
                enabled: false,
                trigger,
            },
        ]),
    )
    .unwrap();
    let text = change.text.unwrap();
    assert!(text.starts_with(original));
    assert!(text.contains(
        "enabled = true\r\ninterval = { every_hours = 48, anchor = \"2026-02-27T09:00:00Z\" }\r\n"
    ));
    assert!(preview.effects.automation_may_schedule_after_save);
    assert!(!preview.effects.automation_historical_catch_up);

    let review = |after| {
        serde_json::to_value(preview_for_review(&preview, |id| {
            assert_eq!(id, "new-rule");
            after
        }))
        .unwrap()
    };
    let minute = |time: &str| {
        time.parse::<jiff::Timestamp>()
            .unwrap()
            .as_second()
            .div_euclid(60)
    };
    let before_anchor = review(Some(minute("2026-02-27T08:59:59Z")));
    assert_eq!(
        before_anchor["diff"][1]["trigger"],
        serde_json::json!({
            "kind": "utc_interval", "every_hours": 48, "anchor": "2026-02-27T09:00:00Z"
        })
    );
    assert_eq!(
        before_anchor["diff"][1]["next_run_utc"],
        "2026-02-27T09:00:00Z"
    );
    assert!(before_anchor["diff"][2].get("next_run_utc").is_none());
    // An estimate uses the review (or confirmed activation) minute, not the
    // preparation time, and never points at the baseline minute itself.
    let at_anchor = review(Some(minute("2026-02-27T09:00:00Z")));
    assert_eq!(at_anchor["diff"][1]["next_run_utc"], "2026-03-01T09:00:00Z");
    let persisted = serde_json::to_value(&preview).unwrap();
    assert!(persisted["diff"][1].get("next_run_utc").is_none());
    assert_eq!(review(None), persisted);
}

#[test]
fn rejects_invalid_interval_parameters_without_echoing_anchor() {
    for (hours, anchor) in [
        (0, "2026-02-27T09:00:00Z"),
        (48, "2026-02-27T09:00:01Z"),
        (48, "2026-02-27T09:00:00.000Z"),
        (48, "2026-02-27T09:00:00+00:00"),
        (48, "2026-02-30T09:00:00Z"),
        (48, "2026-02-27T09:00:00Z\n"),
    ] {
        let error = validate(&set(vec![
            agent("a", "pi", "inspect"),
            rule("a", interval(hours, anchor)),
        ]))
        .unwrap_err()
        .to_string();
        assert!(error.starts_with("invalid: edit 2"));
        assert!(!error.contains(anchor.trim()));
    }
}

#[test]
fn replacing_or_removing_inline_and_dotted_running_preserves_unedited_bytes() {
    for (text, explicit, cleared) in [
        (
            "# before\r\nlimits \t= { \"running\" = 4 } # after\r\n",
            "# before\r\nlimits \t= { \"running\" = 7 } # after\r\n",
            "# before\r\nlimits \t= {  } # after\r\n",
        ),
        (
            "'limits' . 'running' = 4  # keep me\n[sync]\nwatch_secs = 3",
            "'limits' . 'running' = 7  # keep me\n[sync]\nwatch_secs = 3",
            "  # keep me\n[sync]\nwatch_secs = 3",
        ),
        (
            "[limits]\n  running=4  # keep me\n",
            "[limits]\n  running=7  # keep me\n",
            "[limits]\n    # keep me\n",
        ),
    ] {
        let files = [main("# keep the primary"), fragment(text)];
        let (change, _) = build(root(), &files, &set(vec![running(Some(7))])).unwrap();
        assert_eq!(change.name, files[1].name);
        assert_eq!(change.text.as_deref(), Some(explicit));
        let (change, preview) = build(root(), &files, &set(vec![running(None)])).unwrap();
        assert_eq!(change.name, files[1].name);
        assert_eq!(change.text.as_deref(), Some(cleared));
        assert_eq!(
            preview.diff,
            vec![ChangeDiff::LimitsRunning {
                field: ChangeField::LimitsRunning,
                before: RunningValue::Explicit { value: 4 },
                after: RunningValue::Inherited { effective: 4 },
            }]
        );
        assert_eq!(
            preview.effects.running_limit_before,
            preview.effects.running_limit_after
        );
        assert!(!preview.effects.automation_may_schedule_after_save);
    }
}

#[test]
fn materializing_the_default_is_not_an_effective_only_noop() {
    for (text, expected) in [
        ("# no override", "# no override\n\n[limits]\nrunning = 4\n"),
        (
            "limits = {} # no override",
            "limits = { running = 4 } # no override",
        ),
        (
            "[limits] # no override\r\n[sync]\r\nwatch_secs = 3",
            "[limits] # no override\r\nrunning = 4\r\n[sync]\r\nwatch_secs = 3",
        ),
    ] {
        let files = [main(text)];
        let (change, preview) = build(root(), &files, &set(vec![running(Some(4))])).unwrap();
        assert_eq!(change.text.as_deref(), Some(expected));
        assert_eq!(
            preview.diff,
            vec![ChangeDiff::LimitsRunning {
                field: ChangeField::LimitsRunning,
                before: RunningValue::Inherited { effective: 4 },
                after: RunningValue::Explicit { value: 4 },
            }]
        );
        assert!(build(root(), &files, &set(vec![running(None)])).is_err());
        let explicit = set::apply_changes(&files, &[change]).unwrap();
        assert!(build(root(), &explicit, &set(vec![running(Some(4))])).is_err());
    }
}

#[test]
fn adds_new_entries_beside_dotted_ones_but_refuses_inline_container_rewrites() {
    let dotted = "automation.agents.old = { profile = 'pi', instructions = 'old' } # keep\n";
    let proposal = set(vec![
        agent("new", "pi", "new"),
        rule("new", AutomationTrigger::Blocked {}),
    ]);
    let (change, _) = build(root(), &[main(dotted)], &proposal).unwrap();
    assert!(change.text.as_deref().unwrap().starts_with(dotted));
    let inline = "automation = { agents = {} } # keep\n";
    let error = build(root(), &[main(inline)], &proposal).unwrap_err();
    assert!(error.is::<corral_engine::Refusal>());
    assert!(!format!("{error:#}").contains(inline));
}

#[test]
fn refuses_collision_in_another_file_or_activation_of_an_existing_agent() {
    let files = [
        main("[limits]\nrunning = 4\n"),
        fragment(
            "[automation.agents.existing]\nprofile = 'pi'\ninstructions = 'old private instructions'\n",
        ),
    ];
    let collision = set(vec![running(Some(2)), agent("existing", "pi", "new")]);
    let error = build(root(), &files, &collision).unwrap_err().to_string();
    assert!(error.contains("already exists"));
    assert!(!error.contains("old private instructions"));
    let hidden = set(vec![rule("existing", AutomationTrigger::Blocked {})]);
    assert!(
        build(root(), &files, &hidden)
            .unwrap_err()
            .to_string()
            .contains("same proposal")
    );
}

#[test]
fn refuses_saved_orphan_even_when_the_candidate_would_repair_it() {
    let saved = main("[automation.rules.old]\nagent = 'new'\nenabled = true\nevent = 'blocked'\n");
    let proposal = set(vec![agent("new", "pi", "new")]);
    let error = build(root(), &[saved], &proposal).unwrap_err();
    assert!(error.is::<corral_engine::Refusal>());
    let error = format!("{error:#}");
    assert!(error.contains("saved configuration"));
    assert!(!error.contains("automation.rules.old"));
    assert!(!error.contains("unknown agent"));
}

#[test]
fn rejects_duplicate_targets_unsafe_text_and_excess_serialized_edits() {
    for edits in [
        vec![running(Some(1)), running(None)],
        vec![running(Some(0))],
        vec![agent("a", "pi", "one"), agent("a", "pi", "two")],
        vec![agent("a.b", "pi", "instructions")],
        vec![agent("a", "pi\u{202e}", "instructions")],
        vec![agent("a", "pi", "unsafe\x1b[3m")],
        vec![agent(
            "a",
            "pi",
            &"a".repeat(CHANGE_SET_MAX_INSTRUCTIONS_BYTES + 1),
        )],
        vec![
            agent("a", "pi", "x"),
            rule(
                "a",
                AutomationTrigger::UtcCron {
                    expression: "0 0 ? * *".into(),
                },
            ),
        ],
        ["a", "b", "c"]
            .into_iter()
            .map(|id| agent(id, "pi", &"x".repeat(CHANGE_SET_MAX_INSTRUCTIONS_BYTES)))
            .collect(),
    ] {
        let error = validate(&set(edits)).unwrap_err().to_string();
        assert!(error.starts_with("invalid: "));
        assert!(!error.contains("unsafe\x1b"));
    }
}
