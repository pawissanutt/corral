use super::*;

#[test]
fn live_state_attachments_respects_worker_binding() {
    let dir = Path::new("/nonexistent");
    let retained = |binding| {
        Retained::read(
            dir,
            Expected {
                id: "session",
                role: "worker",
                profile: None,
                cwd: dir,
                socket: None,
                pid: None,
                instance_id: None,
                binding,
            },
        )
    };
    let state = SessionState {
        can: vec![Capability {
            id: "attachments".into(),
            unavailable: None,
        }],
        ..SessionState::default()
    };
    let build = retained(None).live_state(state.clone(), true);
    assert_eq!(build.can[0].unavailable, None);
    let worker = retained(Some(("task", "run"))).live_state(state, true);
    assert_eq!(
        worker.can[0].unavailable.as_deref(),
        Some("ACP task workers accept text only")
    );
}
