use super::*;
use crate::{Actor, Engine, Status, as_refusal, runner::FakeRunner};

const ACP: &str = r#"
[harnesses.external]
acp_argv = ["/tmp/example host", "--stdio", "", "{prompt_file}; $HOME"]

[profiles.external]
harness = "external"
model = "adapter model / preview"
effort = "custom effort"
acp_mode = "custom mode"
"#;

#[test]
fn acp_config_round_trips_literal_argv_and_opaque_profile_values() {
    let root = Path::new(".");
    let config = Config::check(root, ACP).unwrap();
    let config = Config::check(root, &toml::to_string(&config).unwrap()).unwrap();
    let harness = &config.harnesses["external"];
    assert!(harness.command.is_empty());
    assert_eq!(
        harness.acp_argv.as_deref().unwrap(),
        ["/tmp/example host", "--stdio", "", "{prompt_file}; $HOME"]
    );
    let profile = &config.profiles["external"];
    assert_eq!(profile.model.as_deref(), Some("adapter model / preview"));
    assert_eq!(profile.effort.as_deref(), Some("custom effort"));
    assert_eq!(profile.acp_mode.as_deref(), Some("custom mode"));
    assert!(config.harnesses["pi"].acp_argv.is_none());
    assert!(config.profiles["pi"].acp_mode.is_none());
}

#[test]
fn acp_argv_checks_count_executable_and_byte_bounds() {
    let mut config = Config::parse(ACP).unwrap();
    let max_arg = "é".repeat(2048);
    let mut max_argv = vec!["host".to_owned(); 32];
    max_argv[31] = max_arg.clone();
    for (argv, field) in [
        (max_argv, None),
        (vec![], Some("acp_argv")),
        (vec!["host".into(); 33], Some("acp_argv")),
        (vec![" \t".into()], Some("acp_argv[0]")),
        (vec!["host".into(), "bad\0arg".into()], Some("acp_argv[1]")),
        (
            vec!["host".into(), format!("{max_arg}x")],
            Some("acp_argv[1]"),
        ),
    ] {
        config.harnesses.get_mut("external").unwrap().acp_argv = Some(argv);
        let problems = config.validate(Path::new("."));
        let expected = field.map(|field| format!("harnesses.external.{field}"));
        assert_eq!(
            problems.len(),
            usize::from(expected.is_some()),
            "{problems:?}"
        );
        assert_eq!(
            problems.first().and_then(|p| p.key.as_ref()),
            expected.as_ref()
        );
    }
}

#[test]
fn acp_config_rejects_legacy_settings_in_check_and_load() {
    let root = crate::tests::tempdir();
    let path = root.path().join("corral.toml");
    // Using the built-in Pi name must not allow Pi launch or fallback settings.
    let invalid = r#"
[harnesses.pi]
acp_argv = ["host"]
command = "legacy shell command"
model_flag = "--model"
effort_flag = "--effort"

[profiles.pi]
harness = "pi"
args = ["--legacy"]
fallback = []

[profiles.stray]
harness = "generic"
acp_mode = "editing"

[automation.agents.triage]
profile = "pi"
instructions = "Report the current state"
"#;
    let problems = Config::check(root.path(), invalid).unwrap_err();
    std::fs::write(&path, invalid).unwrap();
    let load_error = Config::load(&path).unwrap_err().to_string();
    for key in [
        "harnesses.pi.acp_argv",
        "harnesses.pi.model_flag",
        "harnesses.pi.effort_flag",
        "profiles.pi.args",
        "profiles.pi.fallback",
        "profiles.stray.acp_mode",
        "automation.agents.triage.profile",
    ] {
        assert!(
            problems.iter().any(|p| p.key.as_deref() == Some(key)),
            "{problems:?}"
        );
        assert!(load_error.contains(key), "{load_error}");
    }
}

#[test]
fn acp_dispatch_from_incompatible_client_refuses_before_resolving_checkout_or_launching() {
    let root = crate::tests::tempdir();
    let fake = FakeRunner::new();
    let mut engine = Engine::init(root.path(), None).unwrap();
    engine.actor = Actor::Owner;
    engine.runner = Box::new(fake.clone());
    engine.config = Config::check(
        root.path(),
        &format!("{ACP}\n[projects.test]\npath = '.'\nprofile = 'external'\n"),
    )
    .unwrap();
    let task = engine
        .new_task(crate::NewTask {
            title: "do not launch".into(),
            project: Some("test".into()),
            status: Status::Backlog,
            ..Default::default()
        })
        .unwrap();
    let error = engine
        .apply_for_owner_transport(
            crate::Op::Dispatch {
                id: task.id.clone(),
                profile: None,
                base: None,
                acp_mode: None,
            },
            false,
            false,
        )
        .unwrap_err();
    assert!(as_refusal(&error).unwrap().reason.contains("ACP"));
    assert!(fake.starts().is_empty());
    assert!(!engine.state_dir.join("runs").join(&task.id).exists());
    assert_eq!(
        engine.store.require_task(&task.id).unwrap().status,
        Status::Backlog
    );
}

#[test]
fn acp_launch_guards_refuse_even_with_a_shell_command_and_pi_name() {
    use crate::runner::pi::{ChatLaunch, PiRunner};

    // Bypass validation to exercise the launch guards themselves.
    let config = Config::parse("[harnesses.pi]\ncommand = 'echo legacy'\nacp_argv = []").unwrap();
    let harness = &config.harnesses["pi"];
    let profile = &config.profiles["pi"];
    let root = crate::tests::tempdir();
    let context = CommandContext {
        prompt_file: Path::new("prompt.md"),
        name: "T-042",
        task: "T-042",
        worktree: root.path(),
        corral: Path::new("corral-next"),
    };
    assert!(as_refusal(&render_command(harness, profile, &context).unwrap_err()).is_some());

    let fake = FakeRunner::new();
    let dir = root.path().join("chat");
    let error = PiRunner::new(&fake)
        .start_chat(ChatLaunch {
            workspace: root.path(),
            dir: &dir,
            socket_root: None,
            harness,
            profile,
            profile_file: None,
            task: None,
            project: None,
            automation: None,
        })
        .unwrap_err();
    assert!(as_refusal(&error).is_some());
    assert!(!dir.exists());
}
