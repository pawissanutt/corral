use super::*;

struct Fixture {
    workspace: PathBuf,
    checkout: PathBuf,
    data: PathBuf,
    sockets: PathBuf,
    host: PathBuf,
    config: Config,
    _temp: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let workspace = root.join("workspace");
        let checkout = workspace.join("project");
        fs::create_dir_all(&checkout).unwrap();
        let host = root.join("corral-pi");
        fs::write(&host, include_str!("fake_host.py")).unwrap();
        fs::set_permissions(&host, fs::Permissions::from_mode(0o700)).unwrap();
        let config = Config::parse(
            r#"
            [projects.sample]
            path = "project"
            [harnesses.fake]
            acp_argv = ["not-started", "$untouched;*", ""]
            [profiles.fake-profile]
            harness = "fake"
            acp_mode = "saved-mode"
            model = "native-model"
        "#,
        )
        .unwrap();
        Self {
            workspace,
            checkout,
            data: root.join("data"),
            sockets: root.join("s"),
            host,
            config,
            _temp: temp,
        }
    }

    fn reserve<'a>(&'a self, id: &'a str, here: bool) -> AcpBuildLaunch<'a> {
        let dir = self.data.join("build").join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        AcpBuildLaunch {
            workspace: &self.workspace,
            cwd: &self.checkout,
            data_root: &self.data,
            socket_root: Some(&self.sockets),
            id,
            project: Some("sample"),
            name: Some("My Build"),
            here,
            harness_profile: "fake-profile",
            acp_mode: Some("override-mode"),
            model: None,
            effort: Some("opaque-effort"),
        }
    }
}

fn stop_fake(placement: &SessionRef) {
    let reply: serde_json::Value = Client::for_session(placement)
        .unwrap()
        .request("shutdown", json!({}))
        .unwrap();
    assert_eq!(reply, json!({"shutting_down": true}));
}

fn assert_retained_without_argv(dir: &Path) {
    let intent = fs::read_to_string(dir.join("acp-launch.json")).unwrap();
    assert!(!intent.contains("$untouched"));
    assert!(fs::read_dir(dir).unwrap().all(|file| {
        !file
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".acp-spec-")
    }));
}

#[test]
fn acp_launch_checks_placement_for_isolated_build_and_direct_code() {
    let f = Fixture::new();
    let (placement, build) =
        start_build_with_host(&f.config, f.reserve("B-build", false), &f.host).unwrap();
    assert_eq!(build.cwd, f.checkout.join(".worktrees/build-my-build"));
    assert_eq!(
        (build.role.as_str(), build.profile.as_str()),
        ("build", "fake-profile")
    );
    assert_eq!(build.instance_id, build.generation);
    assert!(
        matches!(&placement, SessionRef::Acp { inner, .. } if matches!(inner.as_ref(), SessionRef::Process { pid, .. } if *pid == build.pid))
    );
    assert_retained_without_argv(placement.host_endpoint().unwrap().1);
    stop_fake(&placement);

    let mut config = f.config.clone();
    config.profiles.get_mut("fake-profile").unwrap().acp_mode = None;
    let launch = AcpBuildLaunch {
        acp_mode: None,
        effort: None,
        ..f.reserve("B-default", true)
    };
    let (placement, code) = start_code_with_host(&config, launch, &f.host).unwrap();
    assert_eq!(code.role, "code");
    assert_eq!(code.cwd, f.checkout);
    assert_ne!(code.instance_id, build.instance_id);
    stop_fake(&placement);
}

#[test]
fn acp_launch_refuses_false_ready_or_failure_and_retains_reservation() {
    let f = Fixture::new();
    for (id, here, reason) in [
        (
            "B-wrongnonce",
            false,
            "expected ready identity, generation, or cwd",
        ),
        (
            "B-wrongpid",
            false,
            "recorded process placement and generation",
        ),
        ("B-wrongcwd", true, "changed the selected checkout"),
        (
            "B-notready",
            false,
            "expected ready identity, generation, or cwd",
        ),
        ("B-failed", false, "requested option not advertised"),
    ] {
        let launch = f.reserve(id, here);
        let error = start_build_with_host(&f.config, launch, &f.host)
            .unwrap_err()
            .to_string();
        assert!(error.contains(reason), "{id}: {error}");
        assert!(
            !error.contains("arbitrary peer diagnostic"),
            "{id}: {error}"
        );
        assert_retained_without_argv(&f.data.join("build").join(id));
        assert!(
            start_build_with_host(&f.config, launch, &f.host)
                .unwrap_err()
                .to_string()
                .contains("no longer empty")
        );
    }
}

#[test]
fn acp_launch_validates_settings_and_selected_checkout_before_spawning() {
    let f = Fixture::new();
    let launch = f.reserve("B-invalid", true);
    let mut bad = f.config.clone();
    let fails = |config: &Config, launch: AcpBuildLaunch<'_>| {
        start_build_with_host(config, launch, &f.host)
            .unwrap_err()
            .to_string()
    };
    bad.harnesses.get_mut("fake").unwrap().acp_argv = Some(vec!["bad\0argv".into()]);
    assert!(fails(&bad, launch).contains("invalid ACP executable argv"));
    bad.harnesses.get_mut("fake").unwrap().acp_argv =
        Some(vec!["/missing-corp-test-acp-executable".into()]);
    assert!(fails(&bad, launch).contains("agent executable not found"));
    let big = "é".repeat(2049);
    assert!(
        fails(
            &f.config,
            AcpBuildLaunch {
                effort: Some(&big),
                ..launch
            }
        )
        .contains("invalid ACP effort")
    );
    assert!(
        fails(
            &f.config,
            AcpBuildLaunch {
                harness_profile: "not-configured",
                ..launch
            }
        )
        .contains("unknown ACP harness profile")
    );
    assert!(
        fails(
            &f.config,
            AcpBuildLaunch {
                cwd: &f.workspace,
                ..launch
            }
        )
        .contains("selected workspace project checkout")
    );
    assert!(
        fs::read_dir(f.data.join("build/B-invalid"))
            .unwrap()
            .next()
            .is_none()
    );
}

#[test]
fn acp_launch_single_consumer_for_one_build_reservation() {
    let f = Fixture::new();
    let launch = f.reserve("B-race", true);
    let results = thread::scope(|scope| {
        let launch1 = scope.spawn(|| start_code_with_host(&f.config, launch, &f.host));
        let launch2 = scope.spawn(|| start_code_with_host(&f.config, launch, &f.host));
        [launch1.join().unwrap(), launch2.join().unwrap()]
    });
    assert_eq!(
        results.iter().filter(|res| res.is_ok()).count(),
        1,
        "{results:?}"
    );
    for (placement, _) in results.into_iter().flatten() {
        stop_fake(&placement);
    }
}
