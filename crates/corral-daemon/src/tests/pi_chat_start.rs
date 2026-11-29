//! A profile chosen before Ask's first message: the new quick thread starts on its model, the
//! first input reaches that host once, a failed launch can be retried on a revised choice, and
//! a thread a host has run never takes one.
use super::fake_host::{HostState, Placement};
use super::pi_chat::{chat_host, quick_send};
use super::*;
use corral_protocol::{
    assistant::*,
    session_host::{SESSION_SEND, SessionSend, SessionSent},
};
use std::sync::Mutex;

type Launches = Arc<Mutex<Vec<(String, Option<String>)>>>;

const CONFIG: &str = r#"
[defaults]
profile = 'ask'
auto_dispatch = false
auto_land = false
[profiles.ask]
harness = 'pi'
model = 'openai/default-model'
effort = 'medium'
[profiles.alt]
harness = 'pi'
model = 'anthropic/alt-model'
effort = 'high'
[profiles.broken]
harness = 'pi'
model = 'broken/no-credentials'
"#;

/// A Pi runner that records each launch's model and effort; `broken/…` models never start.
fn fixture() -> (Fixture, Placement, Launches) {
    let launches = Launches::default();
    let seen = Arc::clone(&launches);
    let placement = Placement::new(move |command, dir| {
        let args: Vec<_> = command.get_args().collect();
        let flag = |name: &str| {
            args.windows(2)
                .find(|args| args[0] == name)
                .map(|args| args[1].to_str().unwrap().to_owned())
        };
        let model = flag("--model").unwrap();
        seen.lock().unwrap().push((model.clone(), flag("--effort")));
        (!model.starts_with("broken/"))
            .then(|| chat_host(PathBuf::from(flag("--socket").unwrap()), dir))
    });
    let runner = placement.clone();
    let fixture = Fixture::with_runner(Arc::new(move || Box::new(runner.clone())));
    fs::write(
        fixture.root().join(crate::STATE_DIR).join("corral.toml"),
        CONFIG,
    )
    .unwrap();
    (fixture, placement, launches)
}

fn chosen(cmd: &str, text: &str, profile: &str) -> SessionSend {
    SessionSend {
        profile: Some(profile.into()),
        ..quick_send(cmd, text)
    }
}

/// The owner inputs a host received.
fn inputs(state: &Mutex<HostState>) -> Vec<String> {
    state
        .lock()
        .unwrap()
        .requests
        .iter()
        .filter(|(command, _)| command == "submit_input")
        .map(|(_, args)| args.to_string())
        .collect()
}

fn row(fixture: &Fixture, id: &str) -> corral_protocol::rows::AssistantRow {
    crate::assistant::rows(fixture.shared(), false)
        .unwrap()
        .into_iter()
        .find(|row| row.id == id)
        .unwrap()
}

#[test]
fn a_chosen_profile_starts_the_new_thread_on_its_model_and_survives_a_failed_launch() {
    let (fixture, placement, launches) = fixture();
    let mut owner = Client::connect(&fixture.unix_server());
    let last = || launches.lock().unwrap().last().cloned().unwrap();

    // The chosen model cannot start: the send fails, and the thread stays fresh on that choice.
    let failed = owner
        .call(SESSION_SEND, chosen("broken", "first message", "broken"))
        .unwrap_err();
    assert_ne!(failed.code, rpc::ErrorCode::InvalidParams, "{failed:?}");
    assert_eq!(last(), ("broken/no-credentials".into(), None));
    let fresh = row(&fixture, "A-1");
    assert!(fresh.fresh);
    assert_eq!(fresh.profile.as_deref(), Some("broken"));

    // The owner revises the choice and resends the kept draft: it reaches the new host once.
    let sent: SessionSent = owner.ok(SESSION_SEND, chosen("revised", "first message", "alt"));
    assert_eq!(sent.session, "A-1");
    assert_eq!(last(), ("anthropic/alt-model".into(), Some("high".into())));
    let host = placement.state("A-1");
    let first = inputs(&host);
    assert_eq!(first.len(), 1, "{first:?}");
    assert!(first[0].contains("first message"));
    let started = row(&fixture, "A-1");
    assert!(!started.fresh);
    assert_eq!(started.profile.as_deref(), Some("alt"));

    // A stale fresh composer naming the same profile is refused: the host may run another model.
    let launched = launches.lock().unwrap().len();
    let stale = owner
        .call(SESSION_SEND, chosen("stale", "second", "alt"))
        .unwrap_err();
    assert_eq!(stale.code, rpc::ErrorCode::Refused, "{stale:?}");
    assert_eq!(inputs(&host).len(), 1, "nothing more reached the host");
    assert_eq!(launches.lock().unwrap().len(), launched);

    // Without a choice a new thread starts on the configured default, which never changed.
    owner.ok::<corral_protocol::rows::AssistantRow>(
        ASSISTANT_SESSION,
        AssistantSessionOp::End {
            session: "A-1".into(),
        },
    );
    let default: SessionSent = owner.ok(SESSION_SEND, quick_send("default", "on the default"));
    assert_eq!(default.session, "A-2");
    assert_eq!(
        last(),
        ("openai/default-model".into(), Some("medium".into()))
    );
    assert_eq!(inputs(&placement.state("A-2")).len(), 1);
    assert_eq!(row(&fixture, "A-2").profile.as_deref(), Some("ask"));

    // Only a new quick thread takes a choice.
    let named = owner
        .call(
            SESSION_SEND,
            SessionSend {
                id: "A-2".into(),
                ..chosen("named", "words", "alt")
            },
        )
        .unwrap_err();
    assert_eq!(named.code, rpc::ErrorCode::Refused, "{named:?}");
}
