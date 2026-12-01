use std::{fs, os::unix::fs::PermissionsExt};

use corral_engine::Config;
use corral_protocol::{self as wire, rows::SettingsSnapshot, subscription::Topic};

use super::{
    AcpHostStatus, AcpProtocolStatus, HarnessStatus, PiConfigStatus, harness_facts,
    literal_program, locate,
};
use crate::views::{Rows, tests::Fixture};

fn settings(fixture: &Fixture) -> SettingsSnapshot {
    let shared = &fixture.shared;
    let rows = shared.row_cache.get(shared, Topic::Settings).unwrap();
    let Rows::Settings(rows) = rows.as_ref() else {
        panic!("expected Settings rows");
    };
    rows[0].clone()
}

#[test]
fn settings_use_cached_host_facts_without_leaking_pi_settings_or_reusing_an_old_command() {
    let fixture = Fixture::new();
    let shared = &fixture.shared;
    let sample = || {
        shared
            .harness_inventory
            .update(shared, super::Observation::read(shared.root()))
    };
    let state = shared.root().join(crate::STATE_DIR);
    let executable = state.join("custom-exe");
    let marker = state.join("must-not-run");
    fs::write(
        &executable,
        format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
    )
    .unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    let config = state.join("corral.toml");
    fs::write(
        &config,
        format!(
            "[harnesses.custom]\ncommand = {:?}\n",
            format!("{} --header example-argument", executable.display())
        ),
    )
    .unwrap();
    let fragments = state.join("config");
    fs::create_dir(&fragments).unwrap();
    let agents = fragments.join("agents.toml");
    fs::write(
        &agents,
        r#"
[profiles.reviewer]
harness = "pi"
model = "anthropic-api/claude-opus-5-5"
effort = "high"
description = "description-not-served"
[profiles.second]
harness = "pi"
model = "anthropic-api/claude-opus-5-5"
[configs.main.delegation]
children = ["reviewer", "second"]
[configs.main.web]
api_key = "another-credential-not-served"
"#,
    )
    .unwrap();

    let before = settings(&fixture);
    assert!(before.harness_facts.is_none() && before.pi_config.is_none());
    sample();
    let observed = settings(&fixture);
    let facts = observed.harness_facts.as_ref().unwrap();
    let custom = facts.iter().find(|fact| fact.name == "custom").unwrap();
    assert_eq!(custom.status, HarnessStatus::Installed);
    assert_eq!(custom.executable.as_deref(), executable.to_str());
    assert_eq!(custom.resolved_path.as_deref(), executable.to_str());
    let pi_facts = observed.pi_config.as_ref().unwrap();
    assert_eq!(pi_facts.path, config.to_str().unwrap());
    assert_eq!(pi_facts.status, PiConfigStatus::Read);
    assert_eq!(
        serde_json::to_value(&pi_facts.child_profiles).unwrap(),
        serde_json::json!([
            {"config":"main", "name":"reviewer", "model":"anthropic-api/claude-opus-5-5", "effort":"high"},
            {"config":"main", "name":"second", "model":"anthropic-api/claude-opus-5-5"}
        ])
    );
    let projected = serde_json::to_string(&(facts, pi_facts)).unwrap();
    assert!(!projected.contains("not-served") && !projected.contains("example-argument"));
    assert!(!marker.exists());

    fs::remove_file(&executable).unwrap();
    // Even when the row cache is invalidated, a read cannot update host facts itself.
    shared.publish();
    assert_eq!(settings(&fixture), observed);

    fs::remove_file(&agents).unwrap();
    fs::write(&config, "[harnesses.custom]\ncommand = 'new-command'\n").unwrap();
    shared.refresh_config().unwrap();
    assert!(settings(&fixture).harness_facts.is_none());
    sample();
    assert_eq!(
        settings(&fixture).pi_config.unwrap().status,
        PiConfigStatus::Missing
    );
    fs::write(
        &agents,
        "[configs.broken.delegation]\nchildren = ['missing']\n",
    )
    .unwrap();
    sample();
    let legacy = settings(&fixture).pi_config.unwrap();
    assert_eq!(legacy.status, PiConfigStatus::Unavailable);
    assert!(legacy.child_profiles.is_empty());
}

#[test]
fn acp_discovery_checks_literal_argv_zero_and_host_independently_without_starting_either() {
    let dir = tempfile::tempdir().unwrap();
    let search = dir.path().as_os_str();
    let agent = dir.path().join("agent $literal");
    let host = dir.path().join("corral-pi");
    let marker = dir.path().join("must-not-run");
    let script = format!("#!/bin/sh\ntouch '{}'\n", marker.display());
    fs::write(&agent, &script).unwrap();
    fs::set_permissions(&agent, fs::Permissions::from_mode(0o700)).unwrap();
    let config = Config::parse(
        "[harnesses.external]\nacp_argv = ['agent $literal', 'argument-not-for-health']\n",
    )
    .unwrap();
    let inspect = |search| {
        let fact = harness_facts(&config, search)
            .unwrap()
            .into_iter()
            .find(|fact| fact.name == "external")
            .unwrap();
        assert_eq!(fact.executable.as_deref(), Some("agent $literal"));
        assert_eq!(fact.acp.unwrap().protocol, AcpProtocolStatus::NotProbed);
        assert!(
            !serde_json::to_string(&fact)
                .unwrap()
                .contains("argument-not-for-health")
        );
        fact
    };

    let found = inspect(Some(search));
    assert_eq!(found.status, HarnessStatus::Installed);
    assert_eq!(found.resolved_path.as_deref(), agent.to_str());
    assert_eq!(found.acp.unwrap().host, AcpHostStatus::MissingHost);

    fs::write(&host, &script).unwrap();
    fs::set_permissions(&host, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(&agent, fs::Permissions::from_mode(0o600)).unwrap();
    let missing = inspect(Some(search));
    assert_eq!(missing.status, HarnessStatus::NotFound);
    assert!(missing.resolved_path.is_none());
    assert_eq!(missing.acp.unwrap().host, AcpHostStatus::ExecutablePresent);

    let unknown = inspect(None);
    assert_eq!(unknown.status, HarnessStatus::Unknown);
    assert_eq!(unknown.acp.unwrap().host, AcpHostStatus::NotProbed);
    assert!(!marker.exists());
}

#[test]
fn acp_discovery_does_not_negotiate_sessions_without_a_host() {
    let fixture = Fixture::new();
    let shared = &fixture.shared;
    fs::write(
        shared.root().join(crate::STATE_DIR).join("corral.toml"),
        "[harnesses.pi]\nacp_argv = ['external-agent']\n",
    )
    .unwrap();
    shared
        .acp_host_override
        .set(shared.root().join("missing-corral-pi"))
        .unwrap();
    let welcome = crate::app::dispatch::welcome(
        shared,
        wire::Hello {
            proto: wire::Proto {
                major: wire::PROTO_MAJOR,
                minor: wire::PROTO_MINOR,
            },
            client: wire::ClientInfo {
                kind: "app".into(),
                version: "test".into(),
            },
            caps: vec![
                wire::SETTINGS_V1.into(),
                wire::SESSION_ACP_V1.into(),
                wire::ASSISTANT_V1.into(),
            ],
        },
    );
    assert_eq!(welcome.caps, [wire::SETTINGS_V1]);
}

#[test]
fn executable_lookup_requires_an_observation_not_a_shell_guess() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("demo");
    let search = Some(dir.path().as_os_str());
    fs::write(&exe, "").unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(locate("demo", search), (HarnessStatus::NotFound, None));
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        locate("demo", search),
        (HarnessStatus::Installed, exe.to_str().map(str::to_owned))
    );
    assert_eq!(locate("demo", None), (HarnessStatus::Unknown, None));
    assert_eq!(locate("./demo", search), (HarnessStatus::Unknown, None));
    assert_eq!(literal_program("API_KEY=not-for-display demo"), None);
    assert_eq!(literal_program("${HARNESS} run"), None);
    assert_eq!(literal_program("env demo"), None);
    assert_eq!(
        literal_program("\"corral-pi\" run {model_args}"),
        Some("corral-pi")
    );
}
