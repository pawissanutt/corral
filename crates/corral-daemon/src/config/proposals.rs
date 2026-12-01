//! Immutable workspace config proposals. Only the attached owner RPC dispatch can decide.
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use corral_engine::{Refusal, config::set, refuse};
use corral_protocol::config::{
    AutomationTrigger, ChangeDiff, ChangePreview, ChangeSet, DecideChangeSet, OwnerDecision,
    PrepareChangeSet, ProposalReview, ProposalState, ProposalStatus, ProposalTarget,
};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::{MAIN, StaleRevision, proposal_candidate, publish};
use crate::state::Shared;

mod journal;
use journal::Journal;

const ACTIVE_MAX: usize = 16;
const RETAINED_MAX: usize = 128;
const LIFETIME_SECS: i64 = 60 * 60;
const RETENTION_SECS: i64 = 7 * 24 * 60 * 60;

#[derive(Deserialize, Serialize)]
struct Record {
    id: String,
    submission: String,
    change_set: ChangeSet,
    base_revision: String,
    base_snapshot: set::ProposalBase,
    base_generation: u64,
    candidate_revision: String,
    // This is an allowed-field diff, not a copy of the config file.
    preview: ChangePreview,
    // Captured with the armed witness; only meaningful after confirmed publication.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    activation_minutes: BTreeMap<String, i64>,
    expires: i64,
    phase: Phase,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
enum Phase {
    Pending,
    Armed {
        witness: set::PublicationWitness,
        owner: OwnerReceipt,
    },
    Finished {
        state: ProposalState,
        owner: Option<OwnerReceipt>,
    },
    Unconfirmed {
        owner: OwnerReceipt,
    },
}

#[derive(Clone, Deserialize, Serialize)]
struct OwnerReceipt {
    // Taken from the authenticated connection, never from the request.
    device: String,
    at: String,
}

#[derive(Debug)]
pub(crate) struct NotFound;

impl std::fmt::Display for NotFound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("config_proposal_not_found")
    }
}

impl std::error::Error for NotFound {}

#[derive(Debug)]
pub(crate) struct Unconfirmed;

impl std::fmt::Display for Unconfirmed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("config proposal publication could not be confirmed; check saved Settings and prepare a new proposal if needed")
    }
}

impl std::error::Error for Unconfirmed {}

#[derive(Debug)]
struct PublicationExpired;

impl std::fmt::Display for PublicationExpired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("proposal expired before publication")
    }
}

impl std::error::Error for PublicationExpired {}

impl Record {
    fn status(&self) -> Result<ProposalStatus> {
        let state = match self.phase {
            Phase::Pending | Phase::Armed { .. } => ProposalState::Pending,
            Phase::Finished { state, .. } => state,
            Phase::Unconfirmed { .. } => return Err(Unconfirmed.into()),
        };
        Ok(ProposalStatus {
            id: self.id.clone(),
            state,
            expires_at: Timestamp::from_second(self.expires)?.to_string(),
            saved_revision: (state == ProposalState::Saved)
                .then(|| self.candidate_revision.clone()),
        })
    }

    fn finish(&mut self, state: ProposalState, owner: Option<OwnerReceipt>) {
        if state != ProposalState::Saved {
            self.activation_minutes.clear();
        }
        self.phase = Phase::Finished { state, owner };
    }

    fn pending(&self) -> bool {
        matches!(self.phase, Phase::Pending)
    }
}

pub(crate) fn prepare(shared: &Shared, request: PrepareChangeSet) -> Result<ProposalStatus> {
    ensure!(
        (1..=80).contains(&request.submission.len())
            && request
                .submission
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)),
        "invalid: submission token must use 1–80 ASCII letters, digits, hyphens or underscores"
    );
    proposal_candidate::validate(&request.change_set)?;
    let mut journal = Journal::open(state_dir(shared))?;
    let now = Timestamp::now().as_second();
    journal.prune(now)?;
    if let Some(index) = journal
        .records
        .iter()
        .position(|row| row.submission == request.submission)
    {
        ensure!(
            journal.records[index].change_set == request.change_set,
            refuse(
                "submission token already names a different change set",
                vec![]
            )
        );
        return journal.observe(index, now)?.status();
    }
    // No attempt is in flight while this journal is locked. Reconcile before
    // counting so a lost receipt doesn't indefinitely consume pending capacity.
    for index in 0..journal.records.len() {
        if matches!(journal.records[index].phase, Phase::Armed { .. }) {
            journal.observe(index, now)?;
        }
    }
    let (files, base_snapshot) = saved_base(&journal.dir)?;
    let base_revision = set::revision(&files);
    let base_generation = saved_generation(&journal.dir, &base_revision)?;
    // Superseded proposals must not consume the active quota for this revision.
    for row in journal.records.iter_mut().filter(|row| row.pending()) {
        if now >= row.expires {
            row.finish(ProposalState::Expired, None);
        } else if row.base_revision != base_revision
            || row.base_snapshot != base_snapshot
            || row.base_generation != base_generation
        {
            row.finish(ProposalState::Stale, None);
        }
    }
    ensure!(
        journal.records.len() < RETAINED_MAX
            && journal
                .records
                .iter()
                .filter(|row| {
                    row.expires > now && matches!(row.phase, Phase::Pending | Phase::Armed { .. })
                })
                .count()
                < ACTIVE_MAX,
        refuse(
            "config proposal capacity reached; resolve pending proposals or try again later",
            vec![]
        )
    );
    let (change, preview) = proposal_candidate::build(shared.root(), &files, &request.change_set)?;
    let candidate_revision = set::revision(
        &set::apply_changes(&files, std::slice::from_ref(&change)).map_err(|_| {
            refuse(
                "config proposal exceeds the saved config file limits",
                vec![],
            )
        })?,
    );
    ensure!(
        candidate_revision != base_revision,
        "invalid: proposal does not change the saved configuration"
    );
    let id = format!("{:016x}{:016x}", random_word()?, random_word()?);
    ensure!(
        !journal.records.iter().any(|row| row.id == id),
        "proposal ID collision"
    );
    let record = Record {
        id,
        submission: request.submission,
        change_set: request.change_set,
        base_revision,
        base_snapshot,
        base_generation,
        candidate_revision,
        preview,
        activation_minutes: BTreeMap::new(),
        expires: now + LIFETIME_SECS,
        phase: Phase::Pending,
    };
    let status = record.status()?;
    journal.records.push(record);
    journal.save()?;
    Ok(status)
}

pub(crate) fn status(shared: &Shared, request: ProposalTarget) -> Result<ProposalStatus> {
    with_record(shared, &request.id, Record::status)
}

pub(crate) fn review(shared: &Shared, request: ProposalTarget) -> Result<ProposalReview> {
    with_record(shared, &request.id, |record| {
        let status = record.status()?;
        let review_minute = Timestamp::now().as_second().div_euclid(60);
        let preview =
            proposal_candidate::preview_for_review(&record.preview, |id| match status.state {
                ProposalState::Pending => Some(review_minute),
                ProposalState::Saved => record.activation_minutes.get(id).copied(),
                _ => None,
            });
        Ok(ProposalReview {
            status,
            base_revision: record.base_revision.clone(),
            candidate_revision: record.candidate_revision.clone(),
            preview,
        })
    })
}

fn with_record<T>(shared: &Shared, id: &str, read: impl FnOnce(&Record) -> Result<T>) -> Result<T> {
    let mut journal = Journal::open(state_dir(shared))?;
    let now = Timestamp::now().as_second();
    journal.prune(now)?;
    let index = journal.index(id)?;
    read(journal.observe(index, now)?)
}

pub(crate) fn decide(
    shared: &Shared,
    request: DecideChangeSet,
    owner_device: &str,
) -> Result<ProposalStatus> {
    decide_with_clock(shared, request, owner_device, &Timestamp::now)
}

fn decide_with_clock(
    shared: &Shared,
    request: DecideChangeSet,
    owner_device: &str,
    clock: &impl Fn() -> Timestamp,
) -> Result<ProposalStatus> {
    let mut journal = Journal::open(state_dir(shared))?;
    let now = clock();
    journal.prune(now.as_second())?;
    let index = journal.index(&request.id)?;
    let record = journal.observe(index, now.as_second())?;
    if !record.pending() {
        // The first terminal outcome wins, including on a conflicting duplicate click.
        return record.status();
    }
    let owner = OwnerReceipt {
        device: owner_device.into(),
        at: now.to_string(),
    };
    if request.decision == OwnerDecision::Reject {
        journal.records[index].finish(ProposalState::Rejected, Some(owner));
        journal.save()?;
        return journal.records[index].status();
    }

    let error = apply(shared, &mut journal, index, owner, clock).err();
    if error.is_some() {
        // An error (including persisting the arm) is not proof that no rename occurred.
        journal.reload()?;
    }
    let mut observed_at = clock().as_second();
    if error
        .as_ref()
        .is_some_and(|error| error.is::<PublicationExpired>())
    {
        // The publication guard already saw expiry. A clock correction must not
        // turn this aborted decision back into a pending one.
        observed_at = observed_at.max(journal.records[index].expires);
    }
    // Even on success, confirm we did not publish into a directory that was replaced.
    let record = journal.observe(index, observed_at)?;
    if !record.pending() {
        let status = record.status()?;
        if error.is_some() && status.state == ProposalState::Saved {
            // The writer can fail after the rename, before publish() can refresh views.
            let _ = shared.refresh_config();
        }
        return Ok(status);
    }
    if error.is_some_and(|error| error.is::<StaleRevision>() || error.is::<Refusal>()) {
        journal.records[index].finish(ProposalState::Stale, None);
        journal.save()?;
        return journal.records[index].status();
    }
    bail!("could not save the config proposal; check its status before trying again")
}

fn apply(
    shared: &Shared,
    journal: &mut Journal,
    index: usize,
    owner: OwnerReceipt,
    clock: &impl Fn() -> Timestamp,
) -> Result<()> {
    let record = &journal.records[index];
    let (files, snapshot) = saved_base(&journal.dir)?;
    if snapshot != record.base_snapshot || set::revision(&files) != record.base_revision {
        return Err(StaleRevision.into());
    }
    let (change, preview) = proposal_candidate::build(shared.root(), &files, &record.change_set)
        .map_err(|_| StaleRevision)?;
    if preview != record.preview {
        return Err(StaleRevision.into());
    }
    let interval_ids: Vec<_> = preview
        .diff
        .iter()
        .filter_map(|diff| match diff {
            ChangeDiff::CreateRule {
                id,
                enabled: true,
                trigger: AutomationTrigger::UtcInterval { .. },
                ..
            } => Some(id.as_str()),
            _ => None,
        })
        .collect();
    let id = record.id.clone();
    let base = record.base_revision.clone();
    let candidate = record.candidate_revision.clone();
    let generation = record.base_generation;
    let expires = record.expires;
    let check_deadline = || -> Result<()> {
        ensure!(clock().as_second() < expires, PublicationExpired);
        Ok(())
    };
    publish(
        shared,
        Some(&base),
        &[change],
        None,
        Some((&candidate, generation)),
        |dir, revision, changes| {
            set::write_proposal(
                dir,
                revision,
                &snapshot,
                &changes[0],
                &id,
                |witness| {
                    // The automation fence is held and publish() has staged this exact
                    // candidate's activation baseline. Do not substitute the click time.
                    let mut minutes = if interval_ids.is_empty() {
                        BTreeMap::new()
                    } else {
                        crate::automation::saved_activation_minutes(
                            dir,
                            super::revision_digest(&candidate)?,
                        )
                        // A missing estimate must not prevent an otherwise valid save.
                        .unwrap_or_default()
                    };
                    minutes.retain(|id, _| interval_ids.contains(&id.as_str()));
                    check_deadline()?;
                    let record = &mut journal.records[index];
                    record.activation_minutes = minutes;
                    record.phase = Phase::Armed { witness, owner };
                    journal.save()
                },
                check_deadline,
            )
        },
    )?;
    Ok(())
}

fn state_dir(shared: &Shared) -> PathBuf {
    shared.root().join(crate::STATE_DIR)
}

fn saved_generation(dir: &Path, revision: &str) -> Result<u64> {
    crate::automation::saved_generation(dir, super::revision_digest(revision)?)
        .map_err(|_| anyhow!("could not read the saved configuration generation"))
}

fn read_base(dir: &Path) -> Result<(Vec<set::ConfigFile>, set::ProposalBase)> {
    set::read_proposal_base(dir).map_err(|_| anyhow!("could not read the saved configuration"))
}

fn saved_base(dir: &Path) -> Result<(Vec<set::ConfigFile>, set::ProposalBase)> {
    let (files, base) = read_base(dir)?;
    ensure!(
        files.first().is_some_and(|file| file.name == MAIN),
        "missing saved configuration"
    );
    Ok((files, base))
}

fn random_word() -> Result<u64> {
    getrandom::u64().map_err(|error| anyhow!("generate config proposal ID: {error}"))
}

#[cfg(test)]
#[path = "proposals_tests.rs"]
mod tests;
