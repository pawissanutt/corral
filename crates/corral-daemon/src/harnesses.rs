//! Sample descriptive host facts off the daemon event loop and Settings read path.
use std::{
    ffi::OsStr,
    io::ErrorKind,
    path::Path,
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use corral_engine::{
    Config,
    config::{HarnessKind, ModelSelector},
};
use corral_protocol::rows::{
    AcpHarnessFacts, AcpHostStatus, AcpProtocolStatus, HarnessFact, HarnessStatus, PiChildProfile,
    PiConfigFacts, PiConfigStatus,
};
use rustix::fs::{self, Access, AtFlags};

use crate::state::Shared;

const REFRESH_INTERVAL: Duration = Duration::from_secs(5);
const FACT_BYTES_MAX: usize = 8 * 1024;
const ENTRIES_MAX: usize = 64;

#[derive(Default)]
pub(crate) struct Inventory(Mutex<Observation>);

#[derive(Default, PartialEq, Eq)]
struct Observation {
    harnesses: Option<(String, Vec<HarnessFact>)>,
    pi: Option<(String, PiConfigFacts)>,
}

// A stale mount can block filesystem access indefinitely. Run only one sampler, hold no
// daemon reference during I/O, and never join it as part of shutdown.
pub(crate) fn start_sampler(shared: &Arc<Shared>) {
    let root = shared.root().to_owned();
    let weak = Arc::downgrade(shared);
    if let Err(error) = thread::Builder::new()
        .name("corrald-inventory".into())
        .spawn(move || {
            loop {
                let sample = Observation::read(&root);
                let Some(shared) = weak.upgrade() else { break };
                if shared.lock().stop {
                    break;
                }
                shared.harness_inventory.update(&shared, sample);
                shared.wait(REFRESH_INTERVAL);
                if shared.lock().stop {
                    break;
                }
            }
        })
    {
        eprintln!("corrald harness discovery unavailable: {error}");
    }
}

impl Observation {
    fn read(root: &Path) -> Self {
        let search = std::env::var_os("PATH");
        let Ok(doc) = crate::config::get_at(root) else {
            return Self::default();
        };
        let parsed = crate::config::candidate(&doc).ok();
        let Some(revision) = doc.revision else {
            return Self::default();
        };
        let harnesses = parsed.as_ref().and_then(|config| {
            harness_facts(config, search.as_deref()).map(|facts| (revision.clone(), facts))
        });
        let path = root.join(crate::STATE_DIR).join("corral.toml");
        let pi = pi_config(&path, parsed.as_ref()).map(|facts| (revision, facts));
        Self { harnesses, pi }
    }
}

impl Inventory {
    fn update(&self, shared: &Shared, observation: Observation) {
        let mut previous = self.0.lock().unwrap_or_else(|error| error.into_inner());
        if *previous != observation {
            *previous = observation;
            shared.publish();
        }
    }

    pub(crate) fn facts(
        &self,
        revision: Option<&str>,
    ) -> (Option<Vec<HarnessFact>>, Option<PiConfigFacts>) {
        let observed = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let harnesses = observed
            .harnesses
            .as_ref()
            .and_then(|(sample, facts)| (Some(sample.as_str()) == revision).then(|| facts.clone()));
        let pi = observed
            .pi
            .as_ref()
            .and_then(|(sample, facts)| (Some(sample.as_str()) == revision).then(|| facts.clone()));
        (harnesses, pi)
    }
}

fn harness_facts(config: &Config, search: Option<&OsStr>) -> Option<Vec<HarnessFact>> {
    if config.harnesses.len() > ENTRIES_MAX {
        return None;
    }
    let mut acp_host = None;
    let facts: Vec<_> = config
        .harnesses
        .iter()
        .filter_map(|(name, harness)| {
            let name = display_value(name, 256)?.to_owned();
            let (program, acp) = match &harness.acp_argv {
                Some(argv) => (
                    // This is already argv, so preserve spaces, quoting characters and other
                    // shell metacharacters literally. Only the first element is ever inspected.
                    argv.first()
                        .map(String::as_str)
                        .filter(|value| !value.is_empty() && !value.contains('\0')),
                    Some(*acp_host.get_or_insert_with(|| acp_host_facts(search))),
                ),
                None => (literal_program(&harness.command), None),
            };
            let (status, resolved_path) = program
                .map(|value| locate(value, search))
                .unwrap_or((HarnessStatus::Unknown, None));
            Some(HarnessFact {
                name,
                status,
                executable: program.and_then(|value| display_value(value, 512).map(str::to_owned)),
                resolved_path,
                acp,
            })
        })
        .collect();
    fits(&facts).then_some(facts)
}

fn acp_host_facts(search: Option<&OsStr>) -> AcpHarnessFacts {
    let host = match locate("corral-pi", search).0 {
        HarnessStatus::Installed => AcpHostStatus::ExecutablePresent,
        HarnessStatus::NotFound => AcpHostStatus::MissingHost,
        HarnessStatus::Unknown => AcpHostStatus::NotProbed,
    };
    AcpHarnessFacts {
        host,
        protocol: AcpProtocolStatus::NotProbed,
    }
}

// A legacy harness is a shell template, not an argv array. Only inspect an unambiguous
// first word; do not guess the target of assignments, substitutions or wrappers.
fn literal_program(command: &str) -> Option<&str> {
    let word = command
        .trim_start_matches([' ', '\t'])
        .split([' ', '\t', '\n'])
        .next()?;
    if word.is_empty() || word.len() > 512 {
        return None;
    }
    let word = word
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''))
        .or_else(|| {
            word.strip_prefix('"')
                .and_then(|rest| rest.strip_suffix('"'))
        })
        .unwrap_or(word);
    (word.starts_with(|ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '/' | '.' | '_'))
        && word
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._+-".contains(&b))
        && !matches!(word, "." | ".." | "env" | "exec" | "command"))
    .then_some(word)
}

fn locate(program: &str, search: Option<&OsStr>) -> (HarnessStatus, Option<String>) {
    use HarnessStatus::{Installed, NotFound, Unknown};
    let known = |path: &Path| {
        let status = executable_status(path);
        (
            status,
            (status == Installed)
                .then(|| display_value(path.to_str()?, 1024).map(str::to_owned))
                .flatten(),
        )
    };
    let path = Path::new(program);
    if path.is_absolute() {
        return known(path);
    }
    // Relative commands and PATH components resolve from a run's cwd, not the daemon's.
    let Some(search) = search.filter(|_| !program.contains('/')) else {
        return (Unknown, None);
    };
    let mut status = NotFound;
    for dir in std::env::split_paths(search) {
        if dir.is_absolute() {
            match known(&dir.join(program)) {
                found @ (Installed, _) => return found,
                (NotFound, _) => continue,
                (Unknown, _) => {}
            }
        }
        status = Unknown;
    }
    (status, None)
}

fn executable_status(path: &Path) -> HarnessStatus {
    use HarnessStatus::{Installed, NotFound, Unknown};
    match path.metadata() {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return NotFound,
        Err(error) if absent(&error) => return NotFound,
        Err(_) => return Unknown,
    }
    match fs::accessat(fs::CWD, path, Access::EXEC_OK, AtFlags::EACCESS) {
        Ok(()) => Installed,
        Err(rustix::io::Errno::ACCESS | rustix::io::Errno::NOENT | rustix::io::Errno::NOTDIR) => {
            NotFound
        }
        Err(_) => Unknown,
    }
}

fn absent(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

fn pi_config(path: &Path, config: Option<&Config>) -> Option<PiConfigFacts> {
    let mut facts = PiConfigFacts {
        path: display_value(path.to_str()?, 1024)?.to_owned(),
        status: PiConfigStatus::Unavailable,
        child_profiles: Vec::new(),
    };
    if let Some(config) = config {
        if config.configs.is_empty() {
            facts.status = PiConfigStatus::Missing;
        } else if let Some(profiles) = child_profiles(config) {
            facts.child_profiles = profiles;
            facts.status = PiConfigStatus::Read;
        }
    }
    Some(facts)
}

fn child_profiles(config: &Config) -> Option<Vec<PiChildProfile>> {
    let mut facts = Vec::new();
    for (config_name, settings) in &config.configs {
        let Some(delegation) = &settings.delegation else {
            continue;
        };
        for name in &delegation.children {
            if facts.len() >= ENTRIES_MAX {
                return None;
            }
            let resolved = config
                .resolved(name)
                .filter(|profile| profile.kind == HarnessKind::Pi)?;
            let model = match &resolved.profile.model {
                Some(model) => {
                    let model = ModelSelector::try_from(model.clone()).ok()?;
                    let model = display_value(model.as_str(), 256)?;
                    let provider = model.split_once('/')?.0;
                    if !provider
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
                    {
                        return None;
                    }
                    model.to_owned()
                }
                None => String::new(),
            };
            let effort = resolved
                .profile
                .effort
                .as_deref()
                .filter(|effort| !effort.is_empty())
                .map(|effort| display_value(effort, 64).map(str::to_owned));
            facts.push(PiChildProfile {
                config: display_value(config_name, 96)?.to_owned(),
                name: display_value(name, 96)?.to_owned(),
                model,
                effort: match effort {
                    Some(value) => Some(value?),
                    None => None,
                },
            });
        }
    }
    fits(&facts).then_some(facts)
}

fn display_value(value: &str, max: usize) -> Option<&str> {
    (!value.is_empty() && value.len() <= max && !value.chars().any(char::is_control))
        .then_some(value)
}

fn fits(value: &impl serde::Serialize) -> bool {
    crate::views::json_len(value).is_ok_and(|length| length <= FACT_BYTES_MAX)
}

#[cfg(test)]
#[path = "harnesses_tests.rs"]
mod tests;
