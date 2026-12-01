#![cfg(unix)]

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use corral_engine::{Actor, Applied, Check, CheckResult, Engine, Event, EventKind, Status, Task};
use serde::de::DeserializeOwned;

const BIN: &str = env!("CARGO_BIN_EXE_corral-next");

struct Workspace {
    _fixture: tempfile::TempDir,
    caller: PathBuf,
    root: PathBuf,
    repo: PathBuf,
}

impl Workspace {
    fn new() -> Self {
        let fixture = tempfile::Builder::new()
            .prefix(".corral-test-cli ")
            .tempdir_in(env!("CARGO_MANIFEST_DIR"))
            .unwrap();
        let caller = fixture.path().to_owned();
        let root = caller.join("workspace");
        let repo = root.join("project");
        fs::create_dir_all(&repo).unwrap();
        let workspace = Self {
            _fixture: fixture,
            caller,
            root,
            repo,
        };
        workspace.git(&["init", "-b", "trunk"]);
        for (key, value) in [
            ("user.name", "Corral CLI Test"),
            ("user.email", "corral@example.invalid"),
            ("commit.gpgsign", "false"),
            ("core.hooksPath", "/dev/null"),
        ] {
            workspace.git(&["config", key, value]);
        }
        fs::write(workspace.repo.join(".gitignore"), "/.worktrees/\n").unwrap();
        workspace.git(&["add", ".gitignore"]);
        workspace.git(&["commit", "-m", "base"]);
        workspace.ok(&["init", "--first-id", "42"]);
        let config = workspace.root.join(".corral-next/corral.toml");
        assert!(
            fs::read_to_string(&config)
                .unwrap()
                .contains("# [projects.example]")
        );
        fs::write(
            config,
            r#"
[runner]
mode = "process"

[harnesses.test]
command = '''
set -eu
printf '%s\n' "$CORRAL_TASK" > landed.txt
git add landed.txt
git commit -m "fixture agent change"
{corral} artifact add {task} landed.txt --kind evidence
{corral} done {task} --summary 'Fixture agent finished'
'''

[profiles.test]
harness = "test"

[projects.project]
path = "project"
profile = "test"
gate = ["test -f landed.txt"]
"#,
        )
        .unwrap();
        workspace
    }

    fn command(&self, program: &str, cwd: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(cwd)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
        for key in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "CORRAL_NEXT_BIN",
            "CORRAL_NEXT_ROOT",
            "CORRAL_ACTOR",
        ] {
            command.env_remove(key);
        }
        command
    }

    fn git_output(&self, args: &[&str]) -> Output {
        self.command("git", &self.repo).args(args).output().unwrap()
    }

    fn git(&self, args: &[&str]) -> String {
        success(self.git_output(args))
    }

    fn cli(&self, args: &[&str]) -> Output {
        self.command(BIN, &self.caller)
            .arg("--root")
            .arg(&self.root)
            .args(args)
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        success(self.cli(args))
    }

    fn json<T: DeserializeOwned>(&self, args: &[&str]) -> T {
        let args: Vec<_> = args.iter().copied().chain(["--json"]).collect();
        serde_json::from_str(&self.ok(&args)).unwrap()
    }

    fn new_task(&self, title: &str, extra: &[&str]) -> Applied {
        let args: Vec<_> = ["new", title, "-p", "project"]
            .into_iter()
            .chain(extra.iter().copied())
            .collect();
        self.json(&args)
    }

    fn wait_ready(&self, id: &str, after: u64) -> Event {
        let output = self.cli(&[
            "wait",
            "--for",
            "ready,error,blocked",
            "--task",
            id,
            "--after",
            &after.to_string(),
            "--timeout",
            "10s",
            "--json",
        ]);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{} (worker log: {:?})",
            String::from_utf8_lossy(&output.stderr),
            fs::read_to_string(
                self.root
                    .join(format!(".corral-next/runs/{id}/R1/session.log"))
            )
        );
        let event: Event = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(event.kind, EventKind::Ready, "{event:?}");
        assert_eq!(event.task.as_deref(), Some(id));
        assert!(event.seq > after);
        event
    }
}

fn success(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn routing_label_selects_the_previewed_worker_on_direct_dispatch() {
    let ws = Workspace::new();
    fs::write(
        ws.root.join(".corral-next/corral.toml"),
        r#"
[runner]
mode = 'process'
[harnesses.inert]
command = 'exit 0'
[profiles.pi-terra]
harness = 'inert'
[profiles.pi-opus]
harness = 'inert'
[projects.project]
path = 'project'
[routing_labels.general]
description = 'Ordinary work'
[routing_labels.ui]
description = 'Interface work'
[[routing]]
size = ['s']
profile = 'pi-terra'
[[routing]]
label = 'ui'
profile = 'pi-opus'
"#,
    )
    .unwrap();
    let engine = Engine::open(&ws.root).unwrap();
    let refusal = ws.cli(&["new", "Unclassified work", "-p", "project", "--ready"]);
    assert_eq!(refusal.status.code(), Some(2));
    let message = String::from_utf8(refusal.stderr).unwrap();
    assert!(message.contains("missing routing label"), "{message}");
    assert!(
        message.contains("general") && message.contains("ui"),
        "{message}"
    );
    assert!(
        engine
            .store
            .list_tasks(&Default::default())
            .unwrap()
            .is_empty()
    );

    let fixture = [
        "--size",
        "s",
        "--difficulty",
        "standard",
        "--tag",
        "ui",
        "--tag",
        "bug",
        "--tag",
        "accessibility",
    ];
    let title = "Tighten Corral App transcript spacing and wrap long owner questions";
    let mut argv = vec!["routing", "--title", title, "-p", "project"];
    argv.extend(fixture);
    let draft_preview: serde_json::Value = ws.json(&argv);
    assert_eq!(draft_preview["labels"][1]["label"], "ui");
    assert_eq!(draft_preview["labels"][1]["description"], "Interface work");
    let menu = ws.ok(&["routing"]);
    assert!(menu.contains("ui — Interface work"), "{menu}");

    let task = ws.new_task(title, &fixture).task.unwrap();
    assert_eq!(task.kind, None);
    let view: serde_json::Value = ws.json(&["show", &task.id]);
    let predicted = &view["worker_route"];
    assert_eq!(predicted["state"], "resolved");
    assert_eq!(predicted["profile"], "pi-opus");
    assert_eq!(predicted["label"], "ui");
    assert_eq!(predicted, &draft_preview["route"]);
    let human = ws.ok(&["show", &task.id]);
    assert!(human.contains("Predicted worker: pi-opus"), "{human}");
    let reason = predicted["reason"].as_str().unwrap();
    assert!(!reason.is_empty() && human.contains(reason), "{human}");
    let dispatched: Applied = ws.json(&["dispatch", &task.id]);
    assert_eq!(predicted["profile"], dispatched.run.unwrap().profile);

    let draft = ws
        .new_task("Unclassified work", &["--tag", "bug"])
        .task
        .unwrap();
    let view: serde_json::Value = ws.json(&["show", &draft.id]);
    assert_eq!(view["worker_route"]["state"], "blocked");
    let reason = view["worker_route"]["reason"].as_str().unwrap();
    assert!(reason.contains("missing routing label") && reason.contains("general"));
    let human = ws.ok(&["show", &draft.id]);
    assert!(
        human.contains(&format!("Worker routing blocked: {reason}")),
        "{human}"
    );
    let refusal = ws.cli(&["move", &draft.id, "ready"]);
    assert_eq!(refusal.status.code(), Some(2));
    let message = String::from_utf8(refusal.stderr).unwrap();
    assert!(
        message.contains("missing routing label") && message.contains("general"),
        "{message}"
    );
    assert_eq!(
        engine.store.require_task(&draft.id).unwrap().status,
        Status::Backlog
    );

    let refusal = ws.cli(&["dispatch", &draft.id]);
    assert_eq!(refusal.status.code(), Some(2));
    let message = String::from_utf8(refusal.stderr).unwrap();
    assert!(message.contains("missing routing label"), "{message}");
    assert!(engine.store.list_runs(&draft.id).unwrap().is_empty());
    assert!(!ws.repo.join(".worktrees").join(&draft.id).exists());

    let argv = message
        .lines()
        .filter_map(|line| shlex::split(line.strip_prefix("next: ")?))
        .find(|args| args.last().is_some_and(|arg| arg == "general"))
        .expect("refusal must suggest an edit selecting general");
    assert_eq!(argv[0], BIN);
    success(
        ws.command(&argv[0], &ws.caller)
            .args(&argv[1..])
            .output()
            .unwrap(),
    );
    assert_eq!(
        engine.store.get_task(&draft.id).unwrap().unwrap().tags,
        ["bug", "general"]
    );

    ws.ok(&[
        "edit", &draft.id, "--tag", "bug", "--tag", "general", "--tag", "ui",
    ]);
    let refusal = ws.cli(&["move", &draft.id, "ready"]);
    assert_eq!(refusal.status.code(), Some(2));
    assert!(
        String::from_utf8(refusal.stderr)
            .unwrap()
            .contains("conflicting routing labels")
    );
    ws.ok(&["edit", &draft.id, "--profile", "pi-terra"]);
    ws.ok(&["move", &draft.id, "ready"]);
    let dispatched: Applied = ws.json(&["dispatch", &draft.id, "--profile", "pi-opus"]);
    let worker = dispatched.run.unwrap();
    assert_eq!(worker.profile, "pi-opus");
    let view: serde_json::Value = ws.json(&["show", &draft.id]);
    assert_eq!(view["task"]["status"], "running");
    assert_eq!(view["worker_route"]["state"], "resolved");
    assert_eq!(view["worker_route"]["profile"], "pi-terra");
    assert!(
        view["worker_route"]["reason"]
            .as_str()
            .unwrap()
            .contains("saved")
    );
    assert_eq!(view["runs"][0]["profile"], worker.profile);
    let human = ws.ok(&["show", &draft.id]);
    assert!(human.contains("Predicted worker: pi-terra"), "{human}");
    assert!(
        human.contains(&format!("{} worker: pi-opus", worker.id)),
        "{human}"
    );
}

#[test]
fn headless_agent_lands_and_a_refusal_command_is_runnable() {
    let ws = Workspace::new();
    let created = ws.new_task("land a file", &[]);
    let id = created.task.unwrap().id;
    assert_eq!(id, "T-042");
    let run = ws.json::<Applied>(&["dispatch", &id]).run.unwrap();
    assert_eq!(run.base, "trunk");
    ws.wait_ready(&id, created.seq);
    let landed: Applied = ws.json(&["approve", &id]);
    assert_eq!(landed.task.unwrap().status, Status::Done);
    assert_eq!(ws.git(&["show", "trunk:landed.txt"]).trim_end(), id);
    assert!(!run.worktree.exists());
    assert!(
        !ws.git_output(&[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/{}", run.branch)
        ])
        .status
        .success()
    );

    let view: serde_json::Value = ws.json(&["show", &id]);
    let task: Task = serde_json::from_value(view["task"].clone()).unwrap();
    assert_eq!(task.status, Status::Done);
    let checks: Vec<Check> = serde_json::from_value(view["checks"].clone()).unwrap();
    assert_eq!(checks.len(), 1);
    assert_eq!(checks[0].result, CheckResult::Pass);
    let log: Vec<Event> = ws.json(&["log", &id]);
    assert!(
        log.iter()
            .any(|event| event.kind == EventKind::Done && event.actor == Actor::Agent)
    );
    assert!(log.iter().any(|event| {
        event.kind == EventKind::Artifact
            && event.detail["kind"] == "evidence"
            && event.run.as_deref() == Some(run.id.as_str())
    }));

    let prerequisite = ws.new_task("unmet dependency", &[]).task.unwrap().id;
    let checkout = ws.root.join("release checkout");
    ws.git(&[
        "worktree",
        "add",
        "-b",
        "release",
        checkout.to_str().unwrap(),
    ]);
    let config = ws.root.join(".corral-next/corral.toml");
    let mut text = fs::read_to_string(&config).unwrap();
    text.push_str("\n[defaults]\nbase = \"release\"\n");
    fs::write(config, text).unwrap();
    let dependent = ws.new_task(
        "force a dependency",
        &["--depends-on", &prerequisite, "--base", "release"],
    );
    let dependent = dependent.task.unwrap();
    assert_eq!(dependent.base.as_deref(), Some("release"));
    let dependent_id = dependent.id;
    let edited: Applied = ws.json(&["edit", &dependent_id, "--base", "trunk"]);
    assert_eq!(edited.task.unwrap().base.as_deref(), Some("trunk"));
    let refused = ws.cli(&["dispatch", &dependent_id]);
    assert_eq!(refused.status.code(), Some(2));
    let stderr = String::from_utf8(refused.stderr).unwrap();
    assert!(stderr.starts_with("refused: "));
    let next = stderr
        .lines()
        .find_map(|line| line.strip_prefix("next: "))
        .unwrap();
    assert!(next.ends_with(" --force"), "{next}");
    let argv = shlex::split(next).unwrap();
    assert_eq!(argv[0], BIN);
    success(
        ws.command(&argv[0], &ws.caller)
            .args(&argv[1..])
            .output()
            .unwrap(),
    );
    let ready = ws.wait_ready(&dependent_id, edited.seq);
    assert_eq!(
        ws.cli(&[
            "wait",
            "--task",
            &dependent_id,
            "--after",
            &ready.seq.to_string(),
            "--timeout",
            "0s"
        ])
        .status
        .code(),
        Some(124)
    );
    let trunk = ws.git(&["rev-parse", "refs/heads/trunk"]);
    ws.git(&["branch", "-m", "trunk", "retired-trunk"]);
    let landed: Applied = ws.json(&["approve", &dependent_id, "--onto", "release"]);
    assert_eq!(landed.task.unwrap().status, Status::Done);
    assert_eq!(landed.run.unwrap().base, "trunk");
    assert_eq!(ws.git(&["rev-parse", "refs/heads/retired-trunk"]), trunk);
    assert_eq!(
        fs::read_to_string(checkout.join("landed.txt"))
            .unwrap()
            .trim_end(),
        dependent_id
    );
}

fn legacy_profiles_fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    let state = root.path().join(".corral-next");
    fs::create_dir(&state).unwrap();
    fs::write(
        state.join("corral.toml"),
        r#"
[profiles.worker]
harness = "pi"
model = "openai-codex/worker" # keep model note
effort = "medium"
service_tier = "default"

[harnesses.external]
acp_argv = ["fixture-acp"]

[profiles.external]
harness = "external"
# keep mode note
acp_mode = "review" # keep mode suffix
"#,
    )
    .unwrap();
    fs::write(
        state.join("pi.toml"),
        r#"
[startup]
model = "openai-codex/Startup.Model"
build_model = ""
ask_profile = "worker"

[build.profiles.default]
model = "openai-codex/child"
service_tier = "priority"
role = "Legacy role wording"

[build.delegation]
mode = "proactive"

[[build.delegation.routes]]
match = "Investigate a repository question"
kind = "explore"
profile = "default"
strategy = "prefer_child"

[mcp.servers.docs]
command = "fixture-docs" # keep server note
"#,
    )
    .unwrap();
    root
}

fn migration_cli(root: &Path, args: &[&str]) -> Output {
    Command::new(BIN)
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn migrate_profiles_preserves_model_settings_and_attaches_mcp() {
    let fixture = legacy_profiles_fixture();
    let root = fixture.path();
    let state = root.join(".corral-next");
    let legacy = fs::read(state.join("pi.toml")).unwrap();
    let authored = fs::read(state.join("corral.toml")).unwrap();
    let plan = success(migration_cli(root, &["config", "migrate-profiles"]));
    assert!(plan.contains("Legacy role wording"));
    assert_eq!(fs::read(state.join("corral.toml")).unwrap(), authored);
    assert_eq!(fs::read(state.join("pi.toml")).unwrap(), legacy);
    assert!(!state.join("config").exists());
    success(migration_cli(
        root,
        &["config", "migrate-profiles", "--write"],
    ));
    success(migration_cli(root, &["config", "check"]));
    assert!(!state.join("pi.toml").exists());
    assert_eq!(fs::read(state.join("pi.toml.migrated")).unwrap(), legacy);
    let edited = fs::read_to_string(state.join("corral.toml")).unwrap();
    assert!(edited.contains("# keep mode note\nmode = \"review\" # keep mode suffix"));
    assert!(edited.contains("# keep model note"));
    assert!(
        fs::read_to_string(state.join("config/mcp.toml"))
            .unwrap()
            .contains("# keep server note")
    );
    for (name, model, effort, tier) in [
        ("build-default", "openai-codex/child", "off", "priority"),
        ("worker", "openai-codex/worker", "medium", "default"),
    ] {
        let resolved: serde_json::Value = serde_json::from_str(&success(migration_cli(
            root,
            &["profiles", "resolve", name, "--json"],
        )))
        .unwrap();
        assert_eq!(resolved["model"], model);
        assert_eq!(resolved["effort"], effort);
        assert_eq!(resolved["service_tier"], tier);
        assert_eq!(
            resolved["config"]["mcp"]["servers"]["docs"]["command"],
            "fixture-docs"
        );
        assert_eq!(
            resolved["config"]["delegation"]["default_child"],
            "build-default"
        );
        assert_eq!(
            resolved["config"]["delegation"]["routes"][0]["profile"],
            "build-default"
        );
    }
    let startup: serde_json::Value = serde_json::from_str(&success(migration_cli(
        root,
        &["config", "get", "startup", "--json"],
    )))
    .unwrap();
    assert_eq!(
        startup,
        serde_json::json!({
            "profile": "startup-openai-codex-startup-model",
            // A cleared Build model keeps the migrated settings through model-free `pi`.
            "build_profile": "pi",
            "ask_profile": "worker",
        })
    );
    success(migration_cli(
        root,
        &["config", "migrate-profiles", "--write"],
    ));
    assert_eq!(
        fs::read_to_string(state.join("corral.toml")).unwrap(),
        edited
    );
}

#[test]
fn config_check_names_migration_for_unmigrated_profiles() {
    let fixture = legacy_profiles_fixture();
    let root = fixture.path();
    let output = migration_cli(root, &["config", "check"]);
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("profiles.external.acp_mode was removed"),
        "{error}"
    );
    assert!(error.contains("pi.toml was removed"), "{error}");
    assert!(
        error.contains("corral-next config migrate-profiles"),
        "{error}"
    );

    // A legacy config without named children must still allow default exploration.
    fs::write(
        root.join(".corral-next/pi.toml"),
        "[build]\nmax_parallel = 2\n",
    )
    .unwrap();
    success(migration_cli(
        root,
        &["config", "migrate-profiles", "--write"],
    ));
    let delegation: serde_json::Value = serde_json::from_str(&success(migration_cli(
        root,
        &["config", "get", "configs.main.delegation", "--json"],
    )))
    .unwrap();
    assert_eq!(
        delegation,
        serde_json::json!({ "children": [], "mode": "standard" })
    );
}
