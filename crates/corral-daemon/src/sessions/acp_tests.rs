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
        can: ["attachments", "text_attachments"]
            .map(|id| Capability {
                id: id.into(),
                unavailable: None,
            })
            .into(),
        ..SessionState::default()
    };
    let host = HostCapabilities {
        text_attachment: true,
        ..HostCapabilities::default()
    };
    let build = retained(None).live_state(state.clone(), true, &host);
    let worker = retained(Some(("task", "run"))).live_state(state, true, &host);
    for (build, worker) in build.can[..2].iter().zip(&worker.can[..2]) {
        assert_eq!(build.unavailable, None);
        assert_eq!(
            worker.unavailable.as_deref(),
            Some("ACP task workers accept text only")
        );
    }
}

#[test]
fn acp_hello_capabilities_are_independent_and_default_false() {
    use CardAnswerKind::{Permission, Question};
    let methods = [
        "commands",
        "plan",
        "changes",
        "change_file",
        "context",
        "cards",
        "card_answer",
    ];
    for (advertised, expected) in [
        ("", &[][..]),
        ("commands", &["commands"][..]),
        ("plan", &["plan"][..]),
        ("changes", &["changes", "change_file"][..]),
        ("questions", &[][..]),
    ] {
        let hello = if advertised.is_empty() {
            serde_json::json!({})
        } else {
            serde_json::json!({ (advertised): true })
        };
        let caps: HostCapabilities = serde_json::from_value(hello).unwrap();
        let permitted = methods
            .into_iter()
            .filter(|method| caps.allows(HostAccess::Read(method)))
            .collect::<Vec<_>>();
        assert_eq!(permitted, expected);
    }
    for (cards, questions) in [(false, false), (true, false), (false, true), (true, true)] {
        let caps = HostCapabilities {
            cards,
            questions,
            ..HostCapabilities::default()
        };
        assert_eq!(caps.allows(HostAccess::Cards), cards || questions);
        assert_eq!(caps.allows(HostAccess::CardAnswer(Permission)), cards);
        assert_eq!(caps.allows(HostAccess::CardAnswer(Question)), questions);
    }
}

#[test]
fn acp_live_state_does_not_conflate_telemetry_with_usage_or_keep_invalid_observations() {
    use corral_protocol::session_state::AcpObservation;
    let retained = Retained {
        record: None,
        bound: false,
        worker_input_ready: false,
        worker_run: None,
        dir: "/nonexistent".into(),
    };
    let host = HostCapabilities::default();
    let observation = AcpObservation {
        title: Some("Harness title".into()),
        context_used: Some(13),
        context_size: Some(24),
        ..Default::default()
    };
    let state = SessionState {
        acp_observation: Some(observation.clone()),
        ..SessionState::default()
    };
    let valid = retained.live_state(state.clone(), true, &host);
    assert_eq!(valid.acp_observation.as_ref(), Some(&observation));
    assert!(!valid.usage.is_reported());
    let invalid = SessionState {
        acp_observation: Some(AcpObservation {
            context_size: None,
            ..observation
        }),
        ..state
    };
    assert_eq!(
        retained.live_state(invalid, true, &host).acp_observation,
        None
    );
    let offline = retained.offline_state();
    assert_eq!(offline.acp_observation, None);
    assert!(
        offline
            .can
            .iter()
            .filter(|cap| WORKBENCH_CAPS.contains(&cap.id.as_str()))
            .all(|cap| cap.unavailable.as_deref() == Some(HOST_UNAVAILABLE))
    );
}
