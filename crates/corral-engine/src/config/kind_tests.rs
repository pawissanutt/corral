use std::path::Path;

use super::{Config, HarnessKind, Job, automation::profile_refusal};

#[test]
fn harness_kind_job_eligibility() {
    let kinds = [HarnessKind::Pi, HarnessKind::Acp, HarnessKind::Command];
    for (job, allowed) in [
        (Job::Worker, [true, true, true]),
        (Job::Reviewer, [true, false, true]),
        (Job::Chat, [true, false, false]),
        (Job::Automation, [true, false, false]),
        (Job::Session, [true, true, false]),
        (Job::Child, [true, false, false]),
    ] {
        for (kind, expected) in kinds.into_iter().zip(allowed) {
            assert_eq!(kind.runs(job), expected, "{kind:?} running {job:?}");
        }
    }
}

#[test]
fn automation_accepts_a_pi_kind_harness_under_another_name() {
    let config = Config::parse(
        r#"
[harnesses.wrapped]
kind = "pi"
command = "wrapper corral-pi run {prompt_file}"

[profiles.wrapped]
harness = "wrapped"
"#,
    )
    .unwrap();
    assert_eq!(profile_refusal(&config, "wrapped"), None);
}

#[test]
fn profiles_inherit_model_and_effort_but_cannot_extend_a_child() {
    let text = r#"
[profiles.parent]
harness = "pi"
model = "openai-codex/example"
effort = "medium"

[profiles.child]
extends = "parent"

[profiles.grandchild]
extends = "child"
"#;
    let config = Config::parse(text).unwrap();
    let child = &config.profiles["child"];
    assert_eq!(child.harness, "pi");
    assert_eq!(child.model.as_deref(), Some("openai-codex/example"));
    assert_eq!(child.effort.as_deref(), Some("medium"));
    assert!(config.profiles["grandchild"].model.is_none());
    let key = "profiles.grandchild.extends";
    let message = "cannot extend \"child\", which itself extends another profile";
    assert!(
        config
            .validate(Path::new("."))
            .iter()
            .any(|problem| { problem.key.as_deref() == Some(key) && problem.message == message })
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("corral.toml");
    std::fs::write(&path, text).unwrap();
    let error = Config::load(&path).unwrap_err().to_string();
    assert!(error.contains(key) && error.contains(message), "{error}");
}
