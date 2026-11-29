use std::os::unix::fs::symlink;

use corral_protocol::config::{self, ProjectRegistration, ProjectRegistrationStatus};

use super::*;

#[test]
fn project_add_publishes_only_one_new_project_through_the_local_owner_socket() {
    let fixture = Fixture::with_repository();
    let initial = "# board policy\n[defaults]\nbase = 'main' # inherited\nauto_dispatch = true\nauto_land = true\n\n[projects.existing]\npath = '.' # keep this entry\n";
    let path = fixture.root().join(".corral-next/corral.toml");
    fs::write(&path, initial).unwrap();
    fs::create_dir(fixture.root().join("repo/subdir")).unwrap();
    symlink("repo", fixture.root().join("alias")).unwrap();
    let mut client = Client::connect(&fixture.unix_server());
    let before: ConfigDocument = client.ok(config::CONFIG_GET, config::ConfigGet {});
    let seq_before = fixture
        .shared()
        .engine()
        .unwrap()
        .store
        .latest_seq()
        .unwrap();
    for invalid in [
        json!({"key":"site", "path":"repo/subdir"}),
        json!({"key":"site", "path":"missing"}),
        json!({"key":"site", "path":"repo", "base":"absent"}),
        json!({"key":"site", "path":"repo", "profile":"absent"}),
        json!({"key":"T-2", "path":"repo"}),
        json!({"key":"existing", "path":"repo"}),
    ] {
        assert_eq!(
            client.call(config::PROJECT_ADD, invalid).unwrap_err().code,
            rpc::ErrorCode::Refused
        );
    }
    assert_eq!(
        client
            .call(
                config::PROJECT_ADD,
                json!({"key":"site", "path":"repo", "auto_dispatch":false})
            )
            .unwrap_err()
            .code,
        rpc::ErrorCode::InvalidParams,
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), initial);

    let result: ProjectRegistration = client.ok(config::PROJECT_ADD, json!({
        "key":"site", "path":"alias", "gate":["touch ../registration-ran-a-gate"], "reviewer":"generic",
    }));
    assert_eq!(result.status, ProjectRegistrationStatus::Added);
    assert_eq!(result.path, fixture.root().join("repo").to_str().unwrap());
    assert_eq!(result.base.as_deref(), Some("main"));
    assert!(result.auto_dispatch && result.auto_land);
    let saved = fs::read_to_string(&path).unwrap();
    assert!(saved.starts_with(initial), "{saved}");
    let checked = corral_engine::Config::check(fixture.root(), &saved).unwrap();
    assert_eq!(checked.projects["site"].path, Path::new("repo"));
    assert_eq!(checked.projects["site"].gate, result.gate);
    assert_eq!(checked.projects["site"].reviewer, result.reviewer);
    assert_eq!(checked.projects["site"].base, None); // inherited, not pinned
    assert_eq!(
        fixture
            .shared()
            .engine()
            .unwrap()
            .store
            .latest_seq()
            .unwrap(),
        seq_before
    );
    assert!(!fixture.root().join("registration-ran-a-gate").exists());

    let SubDelta::Projects { delta } = subscribe(&mut client, Topic::Projects) else {
        panic!("expected Projects snapshot");
    };
    assert!(delta.rows.iter().any(|row| row.id == "site"));
    let duplicate: ProjectRegistration = client.ok(
        config::PROJECT_ADD,
        json!({"key":"site", "path":"repo", "base":"not-applied"}),
    );
    assert_eq!(
        duplicate,
        ProjectRegistration {
            status: ProjectRegistrationStatus::AlreadyRegistered,
            ..result
        }
    );
    assert_eq!(
        client
            .call(config::PROJECT_ADD, json!({"key":"other", "path":"alias"}))
            .unwrap_err()
            .code,
        rpc::ErrorCode::Refused
    );
    assert_eq!(
        client
            .call(config::CONFIG_PUT, before.clone())
            .unwrap_err()
            .code,
        rpc::ErrorCode::Conflict
    );
    assert_eq!(
        client
            .call(
                config::CONFIG_PUT,
                ConfigDocument {
                    revision: None,
                    ..before
                }
            )
            .unwrap_err()
            .code,
        rpc::ErrorCode::Refused
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), saved);
}

#[test]
fn project_add_refuses_tcp_before_preparing_a_candidate() {
    let fixture = Fixture::with_repository();
    let shared = fixture.shared();
    let before = crate::config::get(shared).unwrap();
    let (mut conn, mut reader) = UnixStream::pair().unwrap();
    crate::app::dispatch::serve(
        &mut conn,
        &crate::conn::Peer::Tcp(([127, 0, 0, 1], 12345).into()),
        shared,
        rpc::Request {
            jsonrpc: rpc::JSONRPC.into(),
            id: json!(1),
            method: config::PROJECT_ADD.into(),
            params: json!({"key":"other", "path":"repo"}),
        },
        None,
        &mut crate::topics::Subscriptions::new(shared),
    )
    .unwrap();
    let response = read_frame(&mut reader).unwrap().unwrap();
    let reply: rpc::Response = serde_json::from_slice(&response.payload).unwrap();
    let rpc::ResponseOutcome::Error { error } = reply.outcome else {
        panic!("expected unauthorized error");
    };
    assert_eq!(error.code, rpc::ErrorCode::Unauthenticated);
    assert_eq!(crate::config::get(shared).unwrap(), before);
}
