use corral_protocol::config::{self as cfg, ProposalReview, ProposalState, ProposalStatus};

use super::*;

#[test]
fn owner_device_decides_one_exact_revision_without_leaking_the_review_to_the_cli() {
    let fixture = Fixture::new();
    let state = fixture.root().join(crate::STATE_DIR);
    let path = state.join("corral.toml");
    let original = "# unrelated private text\n[limits]\nrunning = 4  # keep this comment\n";
    fs::write(&path, original).unwrap();
    let socket = fixture.unix_server();
    let mut cli = Client::connect(&socket);
    // A far-future anchor keeps the promised first slot independent of test wall-clock timing.
    let anchor = "2090-02-27T09:00:00Z";
    let request = json!({"submission":"fixture-1", "change_set":{"version":1, "edits":[
        {"field":"limits.running", "value":5},
        {"field":"automation.agents", "id":"scout", "profile":"pi", "instructions":"Review only the approved checkout."},
        {"field":"automation.rules", "id":"scout", "agent":"scout", "enabled":true,
         "trigger":{"kind":"utc_interval", "every_hours":48, "anchor":anchor}}
    ]}});
    let status_json = cli.call(cfg::CONFIG_CHANGE_PREPARE, &request).unwrap();
    let status_text = status_json.to_string();
    let pending: ProposalStatus = serde_json::from_value(status_json).unwrap();
    assert_eq!(pending.state, ProposalState::Pending);
    assert!(!status_text.contains("approved checkout"));
    assert!(!status_text.contains("unrelated private text"));
    assert!(!status_text.contains(anchor));
    assert_eq!(
        cli.ok::<ProposalStatus>(cfg::CONFIG_CHANGE_PREPARE, &request),
        pending
    );
    let target = json!({"id":pending.id});
    let decision = json!({"id":pending.id, "decision":"apply"});
    for (method, params) in [
        (cfg::CONFIG_CHANGE_REVIEW, target.clone()),
        (cfg::CONFIG_CHANGE_DECIDE, decision.clone()),
    ] {
        assert_eq!(
            cli.call(method, params).unwrap_err().code,
            rpc::ErrorCode::Unauthenticated
        );
    }
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert!(!state.join("automation/.activation-pending").exists());

    let mut owner = Client::connect(&socket);
    let _: wire::device::DeviceInfo = owner.ok(
        wire::device::DEVICE_ENROL,
        json!({"name":"Owner", "app_version":"fixture"}),
    );
    let review: ProposalReview = owner.ok(cfg::CONFIG_CHANGE_REVIEW, &target);
    assert_eq!(review.status, pending);
    let first_slot = |review: &ProposalReview| {
        review.preview.diff.iter().find_map(|change| match change {
            cfg::ChangeDiff::CreateRule { next_run_utc, .. } => next_run_utc.clone(),
            _ => None,
        })
    };
    assert_eq!(first_slot(&review).as_deref(), Some(anchor));
    let review_text = serde_json::to_string(&review).unwrap();
    assert!(review_text.contains("Review only the approved checkout."));
    assert!(!review_text.contains("unrelated private text"));
    let injected = json!({"id":pending.id,"decision":"apply","toml":"surprise"});
    assert_eq!(
        owner
            .call(cfg::CONFIG_CHANGE_DECIDE, injected)
            .unwrap_err()
            .code,
        rpc::ErrorCode::InvalidParams
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), original);

    let saved: ProposalStatus = owner.ok(cfg::CONFIG_CHANGE_DECIDE, &decision);
    assert_eq!(saved.state, ProposalState::Saved);
    assert_eq!(
        saved.saved_revision.as_deref(),
        Some(review.candidate_revision.as_str())
    );
    let saved_review: ProposalReview = owner.ok(cfg::CONFIG_CHANGE_REVIEW, &target);
    assert_eq!(saved_review.status, saved);
    assert_eq!(first_slot(&saved_review).as_deref(), Some(anchor));
    let changed = fs::read_to_string(&path).unwrap();
    assert!(changed.starts_with(&original.replace("running = 4", "running = 5")));
    let manifest = state.join("automation/.activation-pending");
    let staged = fs::read(&manifest).unwrap();
    assert_eq!(
        owner.ok::<ProposalStatus>(cfg::CONFIG_CHANGE_DECIDE, &decision),
        saved
    );
    assert_eq!(
        cli.ok::<ProposalStatus>(cfg::CONFIG_CHANGE_STATUS, &target),
        saved
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), changed);
    assert_eq!(fs::read(manifest).unwrap(), staged);
}
