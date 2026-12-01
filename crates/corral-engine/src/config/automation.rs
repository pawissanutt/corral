use std::collections::BTreeMap;

use corral_types::ConfigProblem;
use serde::{Deserialize, Serialize};

use super::{Config, HarnessKind, Job, problem};

mod cron;
mod interval;
pub use cron::matches_minute;
pub use interval::{Interval, IntervalSchedule};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Automation {
    pub agents: BTreeMap<String, AgentSpec>,
    pub rules: BTreeMap<String, Rule>,
}

impl Automation {
    pub(super) fn is_empty(&self) -> bool {
        self.agents.is_empty() && self.rules.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentSpec {
    pub profile: String,
    pub instructions: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub agent: String,
    #[serde(default)]
    pub enabled: bool,
    pub event: Option<String>,
    pub cron: Option<String>,
    // The serialized rule is part of the durable activation hash. Keep the
    // legacy event/cron encoding byte-identical when there is no interval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval: Option<Interval>,
}

/// An automation role needs more than a usable interactive or worker host.
/// Resolve the configured harness, even for the built-in `pi` profile name.
pub fn profile_refusal(config: &Config, name: &str) -> Option<String> {
    let Some(profile) = config.profiles.get(name) else {
        return Some(format!("unknown profile {name:?}"));
    };
    let kind = profile.kind(config.harnesses.get(&profile.harness));
    if kind.runs(Job::Automation) {
        return None;
    }
    if kind == HarnessKind::Acp {
        return Some(
            "ACP automation disabled: isolated role policy and budget enforcement are unavailable; \
             the ACP host does not support submit_automation_v2 or retirement, and durable \
             automation receipts and deduplication are unverified"
                .into(),
        );
    }
    Some(format!("profile {name:?} must use the pi harness"))
}

pub(super) fn validate(config: &Config, problems: &mut Vec<ConfigProblem>) {
    for (id, spec) in &config.automation.agents {
        let key = format!("automation.agents.{id}");
        check_id(id, &key, problems);
        if let Some(error) = profile_refusal(config, &spec.profile) {
            problems.push(problem(format!("{key}.profile"), error));
        }
        if !(1..=8192).contains(&spec.instructions.trim().len()) {
            problems.push(problem(
                format!("{key}.instructions"),
                "must contain 1–8192 bytes after trimming whitespace",
            ));
        }
    }
    for (id, rule) in &config.automation.rules {
        let key = format!("automation.rules.{id}");
        check_id(id, &key, problems);
        if !config.automation.agents.contains_key(&rule.agent) {
            problems.push(problem(
                format!("{key}.agent"),
                format!("unknown agent {:?}", rule.agent),
            ));
        }
        match (rule.event.as_deref(), rule.cron.as_deref(), &rule.interval) {
            (Some("blocked"), None, None) => {}
            (Some(_), None, None) => {
                problems.push(problem(format!("{key}.event"), "must be \"blocked\""))
            }
            (None, Some(expression), None) => {
                if let Err(error) = matches_minute(expression, 0) {
                    problems.push(problem(format!("{key}.cron"), error.to_string()));
                }
            }
            (None, None, Some(interval)) => {
                if let Err(error) = interval.schedule() {
                    problems.push(problem(format!("{key}.interval"), error.to_string()));
                }
            }
            _ => problems.push(problem(key, "set exactly one of event, cron or interval")),
        }
    }
}

fn check_id(id: &str, key: &str, problems: &mut Vec<ConfigProblem>) {
    let mut bytes = id.bytes();
    if id.len() > 40
        || !bytes.next().is_some_and(|byte| byte.is_ascii_lowercase())
        || !bytes.all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
    {
        problems.push(problem(key, "ID must match [a-z][a-z0-9_-]{0,39}"));
    }
}

#[cfg(test)]
#[path = "automation_tests.rs"]
mod tests;
