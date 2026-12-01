use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::runner::UncertainWriterLaunch;
use jiff::Timestamp;

const INITIAL: &str = "Task\nCriteria: kept verbatim — α\n";

struct Fixture {
    root: PathBuf,
    checkout: PathBuf,
    sockets: PathBuf,
    host: PathBuf,
    config: Config,
    project: EffectiveProject,
    _temp: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let area = temp.path().canonicalize().unwrap();
        let root = area.join("workspace");
        let checkout = root.join("repo/.worktrees/T-14");
        fs::create_dir_all(&checkout).unwrap();
        let host = area.join("fake-host");
        fs::write(&host, include_str!("fake_worker.py")).unwrap();
        fs::set_permissions(&host, fs::Permissions::from_mode(0o700)).unwrap();
        let config = Config::parse(
            r#"
            [projects.sample]
            path = "repo"
            [projects.sample.env]
            WORKER_PROJECT_ONLY = "not forwarded"
            CORRAL_TASK = "T-14"
            [harnesses.example-acp]
            acp_argv = ["not-a-provider", "unchanged $1"]
            [profiles.example]
            harness = "example-acp"
            model = "native-model"
            effort = "native-effort"
            acp_mode = "saved-mode"
        "#,
        )
        .unwrap();
        let project = config.effective_project("sample").unwrap();
        Self {
            root,
            checkout,
            sockets: area.join("s"),
            host,
            config,
            project,
            _temp: temp,
        }
    }

    fn reserve(&self, id: &str) -> (Run, PathBuf) {
        let run = Run {
            id: id.into(),
            task: "T-14".into(),
            role: Role::Worker,
            profile: "example".into(),
            profile_snapshot: None,
            harness: "example-acp".into(),
            model: Some("native-model".into()),
            effort: Some("native-effort".into()),
            worktree: self.checkout.clone(),
            branch: "task/T-14".into(),
            base: "main".into(),
            base_sha: "test-no-git".into(),
            session: None,
            started: Timestamp::now(),
            ended: None,
            outcome: None,
            summary: None,
            head_sha: None,
            quiet_since: None,
        };
        let dir = run_dir(&self.root, &run);
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        (run, dir)
    }

    fn request<'a>(&'a self, run: &'a Run, dir: &'a Path) -> AcpWorkerLaunch<'a> {
        AcpWorkerLaunch {
            workspace: &self.root,
            run,
            dir,
            socket_root: Some(&self.sockets),
            project: Some(&self.project),
            acp_mode: Some("native-override"),
            attended: run.id != "R2",
            initial: INITIAL,
        }
    }

    fn stage(&self, run: &Run, dir: &Path) -> PendingWorker {
        start_worker_with_host(&self.config, self.request(run, dir), &self.host)
            .unwrap_or_else(|error| panic!("{error:#}"))
    }
}

#[test]
fn worker_launch_attested_idle_rollback_and_wrong_role() {
    let f = Fixture::new();
    for id in ["R1", "R2"] {
        let (run, dir) = f.reserve(id);
        let launch = f.stage(&run, &dir);
        assert!(matches!(launch.session(), SessionRef::Acp { dir: placed, .. } if placed == &dir));
        assert!(dir.join(WORKER_INTENT_FILE).is_file());
        assert!(!fs::read_dir(&dir).unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .as_bytes()
                .starts_with(b".acp-spec-")
        }));
        launch.rollback().unwrap();
    }
    let (run, dir) = f.reserve("R3");
    let error = start_worker_with_host(&f.config, f.request(&run, &dir), &f.host)
        .err()
        .unwrap();
    assert!(error.is::<UncertainWriterLaunch>());
    assert!(format!("{error:#}").contains("expected ready identity"));
    assert!(dir.join(WORKER_INTENT_FILE).is_file());

    let (run, dir) = f.reserve("R4");
    let error = f.stage(&run, &dir).rollback().unwrap_err();
    assert!(format!("{error:#}").contains("never exposed"));
}

#[test]
fn worker_guard_refuses_conflicting_project_env_and_wrong_checkout_or_run_dir() {
    let f = Fixture::new();
    let (mut run, dir) = f.reserve("R1");
    let launch = f.request(&run, &dir);
    for (key, value) in [
        ("CORRAL_TASK", "T-15"),
        ("CORRAL_RUN", "R2"),
        ("CORRAL_ACTOR", "owner"),
        ("CORRAL_NEXT_ROOT", "/elsewhere"),
        ("CORRAL_PROJECT", "other"),
        ("CORRAL_PROFILE", "other"),
    ] {
        let mut project = f.project.clone();
        project.env.insert(key.into(), value.into());
        let wrong = AcpWorkerLaunch {
            project: Some(&project),
            ..f.request(&run, &dir)
        };
        let error = start_worker_with_host(&f.config, wrong, &f.host)
            .err()
            .unwrap();
        assert!(format!("{error:#}").contains(key));
        assert!(!dir.join(WORKER_INTENT_FILE).exists());
    }
    let (_, other) = f.reserve("R2");
    let wrong = AcpWorkerLaunch {
        dir: &other,
        ..launch
    };
    assert!(
        start_worker_with_host(&f.config, wrong, &f.host)
            .err()
            .unwrap()
            .to_string()
            .contains("reservation")
    );
    run.worktree = f.root.join("repo");
    assert!(
        start_worker_with_host(&f.config, f.request(&run, &dir), &f.host)
            .err()
            .unwrap()
            .to_string()
            .contains("chosen task checkout")
    );
    assert!(validate_worker_input(&"\0".repeat(WORKER_INPUT_MAX / 2)).is_err());
}

#[test]
fn worker_initial_reply_and_receipt_are_checked_on_the_verified_connection() {
    let f = Fixture::new();
    let (mut run, dir) = f.reserve("R1");
    let initial = INITIAL;
    let launch = f.stage(&run, &dir);
    run.session = Some(launch.session().clone());
    drop(launch); // Simulate committing placement, then taking a delivery claim.
    assert!(verify_worker_authority(&run).is_err());
    let pre_send = send_reply(&run, "too early", None).unwrap_err();
    assert!(crate::as_refusal(&pre_send).is_some());
    assert_eq!(observe_initial(&run).unwrap(), None);
    assert!(send_initial(&run, "not the staged prompt").is_err());
    assert_eq!(observe_initial(&run).unwrap(), None);
    assert_eq!(
        send_initial(&run, initial).unwrap().input.as_deref(),
        Some("initial:R1")
    );
    assert_eq!(
        observe_initial(&run).unwrap(),
        Some(InitialReceipt::Delivered)
    );
    assert!(send_initial(&run, initial).is_err());
    verify_worker_authority(&run).unwrap();
    let tag = InputTag {
        input_id: "owner:reply",
        to: None,
        typed_at: None,
        device: None,
        follow_up: true,
        attachments: &[],
    };
    assert_eq!(
        send_reply(&run, "hello", Some(tag))
            .unwrap()
            .input
            .as_deref(),
        Some("owner:reply")
    );
    assert_eq!(
        send_reply(&run, "wrong-receipt", None)
            .unwrap_err()
            .to_string(),
        UNKNOWN
    );
    let rejected = send_reply(&run, "reject-reply", None).unwrap_err();
    assert!(crate::as_refusal(&rejected).is_some());
    assert!(!format!("{rejected:#}").contains("untrusted host text"));
    let (conn, deadline) = verified_worker_connection(&run, IO_TIMEOUT).unwrap();
    let cancelled: Value = Client::request_on(conn, "cancel", json!({}), deadline).unwrap();
    assert_eq!(cancelled, json!({"requested": true}));
    crate::runner::acp::request_shutdown(&run).unwrap();
}

#[test]
fn worker_does_not_accept_a_generation_from_the_live_host_alone() {
    let f = Fixture::new();
    let (mut run, dir) = f.reserve("R1");
    let launch = f.stage(&run, &dir);
    run.session = Some(launch.session().clone());
    let path = dir.join(WORKER_INTENT_FILE);
    let mut intent: WorkerIntent = read_private_json(&dir, WORKER_INTENT_FILE).unwrap();
    intent.instance_id = "0123456789abcdef0123456789abcdef".into();
    fs::write(path, serde_json::to_vec(&intent).unwrap()).unwrap();
    assert!(
        send_initial(&run, INITIAL)
            .unwrap_err()
            .to_string()
            .contains("binding")
    );
    launch.rollback().unwrap();
}

#[test]
fn worker_lost_initial_receipt_is_unknown_and_only_inspected() {
    let f = Fixture::new();
    let (mut run, dir) = f.reserve("R5");
    let initial = INITIAL;
    let launch = f.stage(&run, &dir);
    run.session = Some(launch.session().clone());
    assert_eq!(
        send_initial(&run, initial).unwrap_err().to_string(),
        UNKNOWN
    );
    assert_eq!(
        observe_initial(&run).unwrap(),
        Some(InitialReceipt::Delivered)
    );
    // Even a clean owned host exit isn't writer-release proof after admission.
    assert!(launch.rollback().is_err());
}
