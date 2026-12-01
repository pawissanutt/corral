//! The config rename commits a digest-bound, durable pending baseline.
use super::*;

const LIMIT: u64 = 4 * 1024 * 1024;

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Activation {
    pub(super) effective: String,
    pub(super) generation: u64,
    pub(super) cursor: u64,
    pub(super) minute: i64,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Manifest {
    digest: Option<[u8; 32]>,
    generation: u64,
    pub(super) rules: BTreeMap<String, Activation>,
}

/// The staged baselines associated with the pending publication, not an older save
/// of identical bytes. Call under the publication fence before exchanging the file.
pub(crate) fn saved_activation_minutes(
    state_dir: &Path,
    digest: [u8; 32],
) -> Result<BTreeMap<String, i64>> {
    Ok(pending_for(&state_dir.join("automation"), digest)?
        .into_iter()
        .flat_map(|manifest| manifest.rules.into_iter().map(|(id, a)| (id, a.minute)))
        .collect())
}

fn pending_for(dir: &Path, digest: [u8; 32]) -> Result<Option<Manifest>> {
    Ok(read::<Manifest>(&dir.join(".activation-pending"), LIMIT)?
        .filter(|manifest| manifest.digest == Some(digest)))
}

/// Observe the activation for the saved config without taking the fence or recovering it.
pub(super) fn observe(dir: &Path, digest: [u8; 32]) -> Result<Option<Manifest>> {
    let pending = pending_for(dir, digest)?;
    // Read pending first: promotion cannot make both reads miss a publication.
    if pending.is_some() {
        return Ok(pending);
    }
    Ok(read::<Manifest>(&dir.join(".activation"), LIMIT)?
        .filter(|manifest| manifest.digest == Some(digest)))
}

/// The save generation for a live revision, without recovering or modifying activation.
/// Read pending first so a concurrent promotion cannot make both reads miss it.
pub(crate) fn saved_generation(state_dir: &Path, digest: [u8; 32]) -> Result<u64> {
    let dir = state_dir.join("automation");
    let pending = read::<Manifest>(&dir.join(".activation-pending"), LIMIT)?;
    let committed = read::<Manifest>(&dir.join(".activation"), LIMIT)?;
    Ok(pending
        .filter(|manifest| manifest.digest == Some(digest))
        .into_iter()
        .chain(committed)
        .map(|manifest| manifest.generation)
        .max()
        .unwrap_or_default())
}

fn recover(fence: &Fence, digest: [u8; 32]) -> Result<Option<Manifest>> {
    let dir = &fence.dir;
    let pending = dir.join(".activation-pending");
    let committed = dir.join(".activation");
    if let Some(manifest) = read::<Manifest>(&pending, LIMIT)? {
        if manifest.digest == Some(digest) {
            // Make the config rename durable before replacing the previous baseline.
            File::open(dir.parent().context("automation state parent")?)?.sync_all()?;
            fs::rename(&pending, &committed)?;
            File::open(dir)?.sync_all()?;
            return Ok(Some(manifest));
        }
        // A candidate interrupted before publication must not become active later.
        fs::remove_file(&pending)?;
        File::open(dir)?.sync_all()?;
    }
    read(&committed, LIMIT)
}

pub(super) fn load(fence: &Fence, digest: [u8; 32]) -> Result<Option<Manifest>> {
    let Some(mut manifest) = recover(fence, digest)? else {
        return Ok(None);
    };
    if manifest.digest == Some(digest) {
        return Ok(Some(manifest));
    }
    // An observed hand edit supersedes the old baseline. Restoring the old
    // bytes later must not resurrect a cursor after record cleanup.
    if manifest.digest.take().is_some() {
        manifest.rules.clear();
        save(&fence.dir, &fence.dir.join(".activation"), &manifest)?;
    }
    Ok(None)
}

pub(crate) fn stage(
    fence: &Fence,
    current: [u8; 32],
    digest: [u8; 32],
    config: &Config,
    cursor: u64,
    now: Timestamp,
) -> Result<()> {
    let previous = recover(fence, current)?;
    if current == digest {
        return Ok(());
    }
    let mut high_generation = previous.as_ref().map_or(0, |m| m.generation);
    let live = previous.as_ref().filter(|m| m.digest == Some(current));
    let mut current_config = None;
    let mut rules = BTreeMap::new();
    let mut changed = Vec::new();
    let minute = now.as_second().div_euclid(60);
    for (id, rule) in &config.automation.rules {
        ensure!(safe_id(id), "invalid automation rule ID: {id:?}");
        let spec = effective(config, id)?;
        let old = live.and_then(|m| m.rules.get(id));
        if let Some(old) = old.filter(|a| a.effective == spec) {
            rules.insert(id.clone(), old.clone());
            continue;
        }

        let worker = record(&fence.dir.join(format!("{id}.json")))?;
        let mut baseline = old.map_or(minute, |a| a.minute.max(minute));
        if let Some(worker) = worker {
            // Keep the scheduler's high-water mark in the staged interval
            // baseline itself so the saved owner receipt can report it exactly.
            if rule.interval.is_some() {
                baseline = baseline.max(worker.minute);
            }
            high_generation = high_generation.max(worker.generation);
            // A hand-configured rule may already have a durable cursor, even
            // without a manifest baseline. Compare against the live config too:
            // the record might predate an unobserved disable or removal.
            if old.is_none() && worker.effective == spec {
                let live_config = current_config.get_or_insert_with(|| {
                    let document = crate::config::get_in(fence.dir.parent()?).ok()?;
                    if crate::config::document_fingerprint(&document).ok()? != current {
                        return None;
                    }
                    crate::config::candidate(&document).ok()
                });
                if live_config
                    .as_ref()
                    .and_then(|c| effective(c, id).ok())
                    .is_some_and(|effective| effective == spec)
                {
                    rules.insert(
                        id.clone(),
                        Activation {
                            effective: spec,
                            generation: worker.generation,
                            cursor: worker.cursor,
                            minute: worker.minute,
                        },
                    );
                    continue;
                }
            }
        }
        changed.push((id, spec, baseline));
    }
    let generation = high_generation
        .checked_add(1)
        .context("automation generation exhausted")?;
    for (id, effective, minute) in changed {
        rules.insert(
            id.clone(),
            Activation {
                effective,
                generation,
                cursor,
                minute,
            },
        );
    }
    let manifest = Manifest {
        digest: Some(digest),
        generation,
        rules,
    };
    ensure!(
        (serde_json::to_vec(&manifest)?.len() as u64) < LIMIT,
        "oversized automation activation manifest"
    );
    save(
        &fence.dir,
        &fence.dir.join(".activation-pending"),
        &manifest,
    )
}

#[cfg(test)]
#[path = "activation_tests.rs"]
mod tests;
