use std::{fs, io};

use super::*;

#[test]
fn startup_migration_does_not_reuse_profiles_with_extra_launch_settings() {
    let files = [ConfigFile {
        name: MAIN.into(),
        text: r#"
[profiles.with-args]
harness = "pi"
model = "openai-codex/chat"
args = ["--quiet"]

[profiles.with-fallback]
harness = "pi"
model = "openai-codex/build"
fallback = ["openai/other"]
"#
        .into(),
    }];
    let mut docs = Documents::read(&files).unwrap();
    let before = set::parse(&files).unwrap();
    let legacy = r#"
[startup]
model = "openai-codex/chat"
build_model = "openai-codex/build"
"#
    .parse::<DocumentMut>()
    .unwrap();
    migrate_pi(&mut docs, &legacy, &before, None, &mut Plan::default()).unwrap();
    let after = set::parse(&docs.snapshot(&files).unwrap()).unwrap();
    assert_eq!(
        (
            after.startup.profile.as_deref(),
            after.startup.build_profile.as_deref()
        ),
        (
            Some("startup-openai-codex-chat"),
            Some("startup-openai-codex-build")
        ),
    );
}

#[test]
fn default_launch_keeps_legacy_settings_without_a_startup_model() {
    let files = [ConfigFile {
        name: MAIN.into(),
        text: String::new(),
    }];
    let mut docs = Documents::read(&files).unwrap();
    let before = set::parse(&files).unwrap();
    let legacy = "[bash_rules]\ndeny = [\"rm -rf\"]\n"
        .parse::<DocumentMut>()
        .unwrap();
    migrate_pi(&mut docs, &legacy, &before, None, &mut Plan::default()).unwrap();
    let after = set::parse(&docs.snapshot(&files).unwrap()).unwrap();
    let name = after
        .startup
        .profile
        .clone()
        .expect("a default launch profile");
    let resolved = after.resolve_profile(&name).unwrap();
    let config = resolved.config.expect("the default profile names a config");
    assert!(config.settings.contains_key("bash_rules"), "{config:?}");
    assert!(config.delegation.is_some(), "{config:?}");
}

#[test]
fn default_launch_does_not_adopt_an_authored_pi_profiles_model() {
    let files = [ConfigFile {
        name: MAIN.into(),
        text: "[profiles.pi]\nharness = \"pi\"\nmodel = \"openai-codex/costly\"\n".into(),
    }];
    let mut docs = Documents::read(&files).unwrap();
    let before = set::parse(&files).unwrap();
    let legacy = "[bash_rules]\ndeny = [\"rm -rf\"]\n"
        .parse::<DocumentMut>()
        .unwrap();
    migrate_pi(&mut docs, &legacy, &before, None, &mut Plan::default()).unwrap();
    let after = set::parse(&docs.snapshot(&files).unwrap()).unwrap();
    let name = after
        .startup
        .profile
        .clone()
        .expect("a default launch profile");
    let resolved = after.resolve_profile(&name).unwrap();
    assert_eq!(resolved.model, None, "{name} adopted a model");
    let config = resolved.config.expect("the default profile names a config");
    assert!(config.settings.contains_key("bash_rules"), "{config:?}");
}

#[test]
fn cleared_build_model_still_launches_build_with_migrated_settings() {
    let files = [ConfigFile {
        name: MAIN.into(),
        text: String::new(),
    }];
    let mut docs = Documents::read(&files).unwrap();
    let before = set::parse(&files).unwrap();
    let legacy = "[startup]\nmodel = \"openai-codex/chat\"\nbuild_model = \"\"\n\n[bash_rules]\ndeny = [\"rm -rf\"]\n"
        .parse::<DocumentMut>()
        .unwrap();
    migrate_pi(&mut docs, &legacy, &before, None, &mut Plan::default()).unwrap();
    let after = set::parse(&docs.snapshot(&files).unwrap()).unwrap();
    // The daemon's Build default: build_profile, else profile; an empty name means none.
    let build = after
        .startup
        .build_profile
        .as_deref()
        .or(after.startup.profile.as_deref())
        .filter(|name| !name.is_empty())
        .expect("a Build launch profile");
    let resolved = after.resolve_profile(build).unwrap();
    assert_eq!(resolved.model, None, "the cleared Build model came back");
    let config = resolved.config.expect("Build launches with a config");
    assert!(config.settings.contains_key("bash_rules"), "{config:?}");
}

#[test]
fn migration_rejects_zero_build_parallelism_without_writing_files() {
    let root = tempfile::tempdir().unwrap();
    let state = root.path().join(".corral-next");
    fs::create_dir_all(state.join("config")).unwrap();
    fs::write(state.join(MAIN), "# keep main\n").unwrap();
    fs::write(state.join("config/limits.toml"), "[limits]\nrunning = 2\n").unwrap();
    let legacy = "[build]\nmax_parallel = 0\n";
    fs::write(state.join("pi.toml"), legacy).unwrap();
    let config_files = || {
        set::read(&state)
            .unwrap()
            .into_iter()
            .map(|file| (file.name, file.text))
            .collect::<Vec<_>>()
    };
    let before = config_files();
    let mut out = Output {
        program: "test",
        root: Some(root.path()),
        json: false,
        stdout: io::stdout().lock(),
    };
    let result = run(root.path(), true, None, &mut out);
    assert!(result.is_err(), "migration accepted zero build parallelism");
    assert_eq!(fs::read_to_string(state.join("pi.toml")).unwrap(), legacy);
    assert!(!state.join("pi.toml.migrated").exists());
    assert_eq!(config_files(), before);
    let error = result.unwrap_err().to_string();
    assert!(error.contains("configs.main.build.max_parallel"), "{error}");
}
