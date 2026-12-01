use std::path::Path;

use super::*;

const EXAMPLE: &str = r#"
[automation.agents.triage]
profile = "pi"
instructions = "  Summarize what is blocking the task.  "

[automation.rules.on-blocked]
agent = "triage"
event = "blocked"
enabled = true

[automation.rules.daily_digest]
agent = "triage"
cron = "30 9 * * 1-5"

[automation.rules.forty-eight-hours]
agent = "triage"
interval = { every_hours = 48, anchor = "2026-02-27T09:00:00Z" }
"#;

#[test]
fn defaults_and_example_round_trip() {
    let root = Path::new(".");
    let defaults = Config::check(root, "").unwrap();
    assert!(defaults.automation.is_empty());
    assert!(!toml::to_string(&defaults).unwrap().contains("[automation"));

    let config = Config::check(root, EXAMPLE).unwrap();
    assert!(config.automation.rules["on-blocked"].enabled);
    assert!(!config.automation.rules["daily_digest"].enabled);
    assert_eq!(
        config.automation.rules["forty-eight-hours"]
            .interval
            .as_ref()
            .unwrap()
            .every_hours,
        48
    );
    // The daemon hashes these bytes for the durable activation fence. New
    // trigger support must not rebaseline unchanged, already-saved rules.
    assert_eq!(
        serde_json::to_string(&config.automation.rules["on-blocked"]).unwrap(),
        r#"{"agent":"triage","enabled":true,"event":"blocked","cron":null}"#,
    );
    let encoded = toml::to_string(&config).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("corral.toml");
    std::fs::write(&path, encoded).unwrap();
    assert_eq!(Config::load(&path).unwrap().automation, config.automation);
}

#[test]
fn interval_rejects_ambiguous_or_unsupported_schedules() {
    let original = r#"interval = { every_hours = 48, anchor = "2026-02-27T09:00:00Z" }"#;
    for replacement in [
        original.replace("48", "0"),
        original.replace("48", "-1"),
        original.replace("48", "1.5"),
        original.replace("every_hours", "every_days"),
        original.replace("2026-02-27", "2026-02-29"),
        original.replace("00Z", "01Z"),
        original.replace("00Z", "00+00:00"),
        original.replace("T09", " 09"),
        original.replace("Z\"", "Z \""),
        format!("{original}\ncron = '0 9 * * *'"),
        format!("{original}\nevent = 'blocked'"),
    ] {
        assert!(
            Config::check(Path::new("."), &EXAMPLE.replace(original, &replacement)).is_err(),
            "accepted {replacement}",
        );
    }
}

const ACP_PROFILE: &str = r#"
[harnesses.external]
acp_argv = ["not-an-installed-provider"]

[profiles.external]
harness = "external"
"#;

#[test]
fn legacy_pi_rule_stays_eligible_alongside_a_separate_acp_profile() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("corral.toml");
    let text = format!("{EXAMPLE}{ACP_PROFILE}");
    let checked = Config::check(dir.path(), &text).unwrap();
    std::fs::write(&path, text).unwrap();
    assert_eq!(Config::load(&path).unwrap().automation, checked.automation);
    assert!(checked.automation.rules["on-blocked"].enabled);
}

#[test]
fn acp_automation_is_rejected_by_check_and_load_even_under_the_pi_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("corral.toml");
    for text in [
        format!("{}{ACP_PROFILE}", EXAMPLE.replace("\"pi\"", "\"external\"")),
        format!("{EXAMPLE}\n[harnesses.pi]\nacp_argv = ['not-an-installed-provider']\n"),
    ] {
        // A disabled unsupported rule isn't a valid policy to stage either.
        for text in [
            text.clone(),
            text.replace("enabled = true", "enabled = false"),
        ] {
            let problems = Config::check(dir.path(), &text).unwrap_err();
            assert_eq!(problems.len(), 1, "{problems:?}");
            let key = "automation.agents.triage.profile";
            assert_eq!(problems[0].key.as_deref(), Some(key));
            let reason = &problems[0].message;
            assert!(reason.starts_with("ACP automation disabled: "), "{reason}");
            for gate in [
                "isolated role policy",
                "budget",
                "submit_automation_v2",
                "retirement",
                "receipts",
                "deduplication",
            ] {
                assert!(reason.contains(gate), "{reason}");
            }
            std::fs::write(&path, text).unwrap();
            let error = Config::load(&path).unwrap_err().to_string();
            assert!(error.contains(key) && error.contains(reason), "{error}");
        }
    }
}

#[test]
fn invalid_automation_is_rejected_by_check_and_load() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("corral.toml");
    for (original, replacement, key, message) in [
        (
            "agent = \"triage\"\ncron",
            "agent = \"missing\"\ncron",
            "automation.rules.daily_digest.agent",
            "unknown agent",
        ),
        (
            "\"pi\"",
            "\"missing\"",
            "automation.agents.triage.profile",
            "unknown profile",
        ),
        (
            "\"pi\"",
            "\"omp\"",
            "automation.agents.triage.profile",
            "pi harness",
        ),
        (
            "cron = \"30 9 * * 1-5\"",
            "event = \"blocked\"\ncron = \"30 9 * * 1-5\"",
            "automation.rules.daily_digest",
            "exactly one",
        ),
        (
            "cron = \"30 9 * * 1-5\"",
            "",
            "automation.rules.daily_digest",
            "exactly one",
        ),
        (
            "30 9 * * 1-5",
            "0 30 9 * * 1-5",
            "automation.rules.daily_digest.cron",
            "five",
        ),
        (
            "\"blocked\"",
            "\"done\"",
            "automation.rules.on-blocked.event",
            "blocked",
        ),
        (
            "rules.on-blocked",
            "rules.0bad",
            "automation.rules.0bad",
            "ID must match",
        ),
        (
            "  Summarize what is blocking the task.  ",
            "   ",
            "automation.agents.triage.instructions",
            "8192 bytes",
        ),
    ] {
        let invalid = EXAMPLE.replace(original, replacement);
        let problems = Config::check(dir.path(), &invalid).unwrap_err();
        assert!(
            problems.iter().any(|problem| {
                problem.key.as_deref() == Some(key) && problem.message.contains(message)
            }),
            "expected {key}: {message}, got {problems:?}"
        );
        std::fs::write(&path, invalid).unwrap();
        let error = Config::load(&path).unwrap_err().to_string();
        assert!(error.contains(key) && error.contains(message), "{error}");
    }
}
