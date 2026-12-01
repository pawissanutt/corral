use std::{cell::Cell, fs};

use corral_protocol::config::{ChangeEdit, ConfigDocument, ConfigFileDocument};

use super::*;
use crate::{config, tests::Fixture};

fn request(submission: &str, value: usize) -> PrepareChangeSet {
    PrepareChangeSet {
        submission: submission.into(),
        change_set: ChangeSet {
            version: 1,
            edits: vec![ChangeEdit::LimitsRunning { value: Some(value) }],
        },
    }
}

fn target(id: &str) -> ProposalTarget {
    ProposalTarget { id: id.into() }
}

fn decision(id: &str, decision: OwnerDecision) -> DecideChangeSet {
    DecideChangeSet {
        id: id.into(),
        decision,
    }
}

#[test]
fn declined_expired_and_competing_proposals_never_publish() {
    let fixture = Fixture::new();
    let shared = fixture.shared();
    let before = config::get(shared).unwrap();
    let request_a = request("a", 2);
    let a = prepare(shared, request_a.clone()).unwrap();
    assert!(
        prepare(shared, request("a", 3))
            .unwrap_err()
            .is::<Refusal>()
    );
    assert_eq!(
        decide(shared, decision(&a.id, OwnerDecision::Reject), "owner")
            .unwrap()
            .state,
        ProposalState::Rejected
    );
    assert_eq!(
        decide(shared, decision(&a.id, OwnerDecision::Apply), "owner")
            .unwrap()
            .state,
        ProposalState::Rejected
    );
    assert_eq!(
        prepare(shared, request_a).unwrap().state,
        ProposalState::Rejected
    );

    let b = prepare(shared, request("b", 3)).unwrap();
    {
        let mut journal = Journal::open(state_dir(shared)).unwrap();
        let index = journal.index(&b.id).unwrap();
        journal.records[index].expires = Timestamp::now().as_second();
        journal.save().unwrap();
    }
    assert_eq!(
        decide(shared, decision(&b.id, OwnerDecision::Apply), "owner")
            .unwrap()
            .state,
        ProposalState::Expired
    );
    assert_eq!(config::get(shared).unwrap(), before);
    assert!(
        !state_dir(shared)
            .join("automation/.activation-pending")
            .exists()
    );

    let c = prepare(shared, request("c", 2)).unwrap();
    let competing = config::put(
        shared,
        ConfigDocument {
            toml: format!("# already reviewed elsewhere\n{}", before.toml),
            ..before
        },
    )
    .unwrap();
    let stale = decide(shared, decision(&c.id, OwnerDecision::Apply), "owner").unwrap();
    assert_eq!(stale.state, ProposalState::Stale);
    assert_eq!(stale.saved_revision, None);
    assert_eq!(config::get(shared).unwrap(), competing);
}

#[test]
fn expiry_after_arming_prevents_publication_and_is_terminal() {
    let fixture = Fixture::new();
    let shared = fixture.shared();
    let before = config::get(shared).unwrap();
    let proposal = prepare(shared, request("short-lived", 2)).unwrap();
    let deadline: Timestamp = proposal.expires_at.parse().unwrap();
    let just_before = Timestamp::from_second(deadline.as_second() - 1).unwrap();
    let file = state_dir(shared).join(journal::JOURNAL);
    let advanced = Cell::new(false);
    let clock = || {
        let journal: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        let armed = journal["records"][0]["phase"]["phase"] == "armed";
        if armed && !advanced.replace(true) {
            return deadline;
        }
        // An expired decision stays terminal even if the clock moves back.
        just_before
    };

    let apply = decision(&proposal.id, OwnerDecision::Apply);
    let expired = decide_with_clock(shared, apply.clone(), "owner", &clock).unwrap();
    assert!(
        advanced.get(),
        "the fake clock must advance only after arming"
    );
    assert_eq!(config::get(shared).unwrap(), before);
    assert_eq!(expired.state, ProposalState::Expired);
    assert_eq!(expired.saved_revision, None);
    assert_eq!(status(shared, target(&proposal.id)).unwrap(), expired);
    assert_eq!(decide(shared, apply, "owner").unwrap(), expired);
    assert_eq!(config::get(shared).unwrap(), before);
}

#[test]
fn recovery_distinguishes_our_rename_from_a_competing_save_of_the_same_candidate() {
    let fixture = Fixture::new();
    let shared = fixture.shared();
    let dir = state_dir(shared);
    let request_a = request("a", 2);
    let a = prepare(shared, request_a.clone()).unwrap();
    let owner = OwnerReceipt {
        device: "fixture".into(),
        at: Timestamp::now().to_string(),
    };
    let before = config::get(shared).unwrap();
    let (files, snapshot) = saved_base(&dir).unwrap();
    let (change, _) =
        proposal_candidate::build(shared.root(), &files, &request_a.change_set).unwrap();
    let base = before.revision.as_deref().unwrap();
    {
        let mut journal = Journal::open(dir.clone()).unwrap();
        let index = journal.index(&a.id).unwrap();
        // Simulate interruption with a durable apply intent but before publication.
        let result = set::write_proposal(
            &dir,
            base,
            &snapshot,
            &change,
            &a.id,
            |witness| {
                journal.records[index].phase = Phase::Armed {
                    witness,
                    owner: owner.clone(),
                };
                journal.save()?;
                bail!("interrupted before rename");
            },
            || panic!("an interrupted arm must stop before exchange"),
        );
        assert!(result.is_err());
    }
    assert_eq!(config::get(shared).unwrap(), before);
    let competing = config::put(
        shared,
        ConfigDocument {
            toml: change.text.unwrap(),
            ..before
        },
    )
    .unwrap();
    let stale = status(shared, target(&a.id)).unwrap();
    assert_eq!(stale.state, ProposalState::Stale);
    assert_eq!(stale.saved_revision, None);

    let b = prepare(shared, request("b", 7)).unwrap();
    let review = review(shared, target(&b.id)).unwrap();
    {
        let mut journal = Journal::open(dir.clone()).unwrap();
        let index = journal.index(&b.id).unwrap();
        // Simulate interruption after the normal fenced save, before persisting Saved.
        apply(shared, &mut journal, index, owner, &Timestamp::now).unwrap();
        assert!(matches!(journal.records[index].phase, Phase::Armed { .. }));
    }
    let current = config::get(shared).unwrap();
    assert_eq!(
        current.revision.as_deref(),
        Some(review.candidate_revision.as_str())
    );
    let later = config::put(
        shared,
        ConfigDocument {
            toml: competing.toml,
            ..current
        },
    )
    .unwrap();
    let after_expiry = b.expires_at.parse::<Timestamp>().unwrap();
    let recovered = decide_with_clock(
        shared,
        decision(&b.id, OwnerDecision::Apply),
        "owner",
        &|| after_expiry,
    )
    .unwrap();
    assert_eq!(recovered.state, ProposalState::Saved);
    assert_eq!(recovered.saved_revision, Some(review.candidate_revision));
    assert_eq!(config::get(shared).unwrap(), later);
}

#[test]
fn restoring_old_bytes_does_not_revive_proposals_or_block_their_replacement() {
    let fixture = Fixture::new();
    let shared = fixture.shared();
    let dir = state_dir(shared);
    fs::create_dir(dir.join("config")).unwrap();
    let before = config::get(shared).unwrap();
    let first = prepare(shared, request("first", 2)).unwrap();
    for n in 1..ACTIVE_MAX {
        prepare(shared, request(&format!("pending-{n}"), 2)).unwrap();
    }
    assert!(
        prepare(shared, request("fresh", 3))
            .unwrap_err()
            .is::<Refusal>()
    );
    let extra = ConfigFileDocument {
        name: "config/extra.toml".into(),
        toml: "# new fragment".into(),
        delete: false,
    };
    let competing = config::put(
        shared,
        ConfigDocument {
            files: vec![extra.clone()],
            ..before.clone()
        },
    )
    .unwrap();
    let restored = config::put(
        shared,
        ConfigDocument {
            files: vec![ConfigFileDocument {
                delete: true,
                ..extra
            }],
            ..competing
        },
    )
    .unwrap();
    assert_eq!(restored, before); // The public Settings revision remains content-based.
    // Model a filesystem where both directory changes fit in one timestamp tick.
    // Make the old stamps compare equal without changing their recorded save generation.
    let (_, aliased) = saved_base(&dir).unwrap();
    {
        let mut journal = Journal::open(dir).unwrap();
        for row in &mut journal.records {
            row.base_snapshot = aliased.clone();
        }
        journal.save().unwrap();
    }
    assert_eq!(
        prepare(shared, request("fresh", 3)).unwrap().state,
        ProposalState::Pending
    );
    assert_eq!(
        decide(shared, decision(&first.id, OwnerDecision::Apply), "owner")
            .unwrap()
            .state,
        ProposalState::Stale
    );
    assert_eq!(config::get(shared).unwrap(), before);
}

#[test]
fn copied_or_replaced_journal_cannot_move_a_proposal_between_workspaces() {
    let fixture = Fixture::new();
    let shared = fixture.shared();
    let dir = state_dir(shared);
    let pending = prepare(shared, request("a", 2)).unwrap();
    let mut journal = Journal::open(dir.clone()).unwrap();
    let index = journal.index(&pending.id).unwrap();
    let owner = OwnerReceipt {
        device: "fixture".into(),
        at: Timestamp::now().to_string(),
    };
    apply(shared, &mut journal, index, owner, &Timestamp::now).unwrap();
    // The config was written to this directory, but the workspace path is swapped
    // before the owner/app can receive a positively confirmed receipt.
    let moved = dir.with_extension("old");
    fs::rename(&dir, &moved).unwrap();
    fs::create_dir(&dir).unwrap();
    let row = journal
        .observe(index, Timestamp::now().as_second())
        .unwrap();
    assert!(row.status().unwrap_err().is::<Unconfirmed>());
    assert!(!dir.join(journal::JOURNAL).exists());
    // Even if an owner manually copies the entire visible config and journal,
    // another directory has no authority to expose the old review.
    for name in [MAIN, journal::JOURNAL] {
        fs::copy(moved.join(name), dir.join(name)).unwrap();
    }
    drop(journal);
    assert!(
        review(shared, target(&pending.id))
            .unwrap_err()
            .is::<NotFound>()
    );
    let fresh = prepare(shared, request("a", 3)).unwrap();
    assert_eq!(fresh.state, ProposalState::Pending);

    // Even a same-filesystem transplant of the whole state directory is foreign.
    let other = Fixture::new();
    let other_dir = state_dir(other.shared());
    fs::rename(&other_dir, other_dir.with_extension("old")).unwrap();
    fs::rename(&dir, &other_dir).unwrap();
    assert!(
        review(other.shared(), target(&fresh.id))
            .unwrap_err()
            .is::<NotFound>()
    );
}
