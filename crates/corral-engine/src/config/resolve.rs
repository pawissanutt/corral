use std::collections::BTreeMap;

use anyhow::{Context, Result};
use corral_types::ConfigProblem;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{
    Config, Delegation, DelegationMode, DelegationRoute, HarnessKind, Job, ModelSelector, Resolved,
    agent_config, set,
};
use crate::error::refuse;

/// The effective profile and agent config, independent of the files that defined them.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResolvedProfile {
    pub v: u32,
    pub name: String,
    pub extends: Option<String>,
    pub harness: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness_digest: Option<String>,
    pub kind: HarnessKind,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub mode: Option<String>,
    pub args: Vec<String>,
    pub fallback: Option<Vec<ModelSelector>>,
    pub service_tier: Option<String>,
    pub description: Option<String>,
    pub config: Option<ResolvedAgentConfig>,
    // Omitted while computing the digest. Keep declaration order for hashing.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub digest: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResolvedAgentConfig {
    pub name: String,
    pub mcp: ResolvedMcp,
    #[serde(flatten)]
    pub settings: BTreeMap<String, Value>,
    pub delegation: Option<ResolvedDelegation>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResolvedMcp {
    pub servers: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResolvedDelegation {
    pub children: Vec<ResolvedChild>,
    pub default_child: Option<String>,
    pub review_child: Option<String>,
    pub mode: DelegationMode,
    pub routes: Vec<DelegationRoute>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResolvedChild {
    pub name: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub service_tier: Option<String>,
    pub description: Option<String>,
}

impl Config {
    pub fn resolve_profile(&self, name: &str) -> Result<ResolvedProfile> {
        let resolved = self.require_resolved(name)?;
        let profile = resolved.profile;
        let mut problems = self.resolution_problems(&resolved);
        profile.validate_config(name, self, &mut problems);
        reject_problems(&problems)?;
        let config = profile
            .config
            .as_deref()
            .map(|name| self.resolve_agent_config(name))
            .transpose()?;
        let harness =
            serde_json::to_vec(resolved.harness).context("serialize harness for digest")?;
        let mut result = ResolvedProfile {
            v: 1,
            name: name.into(),
            extends: profile.extends.clone(),
            harness: resolved.harness_name.into(),
            harness_digest: Some(format!("{:x}", Sha256::digest(harness))),
            kind: resolved.kind,
            model: profile.model.clone(),
            effort: profile.effort.clone(),
            mode: profile.acp_mode.clone(),
            args: profile.args.clone(),
            fallback: profile.fallback.clone(),
            service_tier: profile.service_tier.clone(),
            description: profile.description.clone(),
            config,
            digest: String::new(),
        };
        let payload =
            serde_json::to_vec(&result).context("serialize effective profile for digest")?;
        result.digest = format!("{:x}", Sha256::digest(payload));
        Ok(result)
    }

    pub fn check_job(&self, name: &str, job: Job) -> Result<()> {
        let kind = self.require_resolved(name)?.kind;
        if kind.runs(job) {
            return Ok(());
        }
        let kind = match kind {
            HarnessKind::Pi => "pi",
            HarnessKind::Acp => "acp",
            HarnessKind::Command => "command",
        };
        let job = match job {
            Job::Worker => "worker",
            Job::Reviewer => "reviewer",
            Job::Chat => "chat",
            Job::Automation => "automation",
            Job::Session => "session",
            Job::Child => "child",
        };
        Err(refuse(
            format!("profile {name:?} uses a {kind} harness, which cannot run {job}"),
            vec![],
        ))
    }

    fn require_resolved<'a>(&'a self, name: &'a str) -> Result<Resolved<'a>> {
        self.resolved(name).ok_or_else(|| {
            let reason = match self.profiles.get(name) {
                Some(profile) => format!(
                    "profile {name:?} uses unknown harness {:?}",
                    profile.harness
                ),
                None => format!("unknown profile {name:?}"),
            };
            refuse(reason, vec![])
        })
    }

    fn resolution_problems(&self, resolved: &Resolved<'_>) -> Vec<ConfigProblem> {
        let profile = resolved.profile;
        let name = resolved.name;
        let mut problems: Vec<_> = profile
            .extends_problem(name, &self.profiles)
            .into_iter()
            .collect();
        profile.validate(name, Some(resolved.harness), &mut problems);
        problems
    }

    fn resolve_agent_config(&self, name: &str) -> Result<ResolvedAgentConfig> {
        let config = self
            .configs
            .get(name)
            .with_context(|| format!("unknown config {name:?}"))?;
        let mut problems = Vec::new();
        config.validate(self, name, &mut problems);
        let mut servers = BTreeMap::new();
        for name in config.mcp.as_deref().unwrap_or_default() {
            if let Some(value) = self.mcp.servers.get(name) {
                agent_config::validate_server(name, value, &mut problems);
                servers.insert(name.clone(), json_value(value));
            }
        }
        reject_problems(&problems)?;
        let delegation = config
            .delegation
            .as_ref()
            .map(|delegation| self.resolve_delegation(delegation))
            .transpose()?;
        Ok(ResolvedAgentConfig {
            name: name.into(),
            mcp: ResolvedMcp { servers },
            settings: config
                .settings
                .iter()
                .map(|(key, value)| (key.clone(), json_value(value)))
                .collect(),
            delegation,
        })
    }

    fn resolve_delegation(&self, delegation: &Delegation) -> Result<ResolvedDelegation> {
        let children = delegation
            .children
            .iter()
            .map(|name| {
                let resolved = self.require_resolved(name)?;
                reject_problems(&self.resolution_problems(&resolved))?;
                let profile = resolved.profile;
                Ok(ResolvedChild {
                    name: name.clone(),
                    model: profile.model.clone(),
                    effort: profile.effort.clone(),
                    service_tier: profile.service_tier.clone(),
                    description: profile.description.clone(),
                })
            })
            .collect::<Result<_>>()?;
        Ok(ResolvedDelegation {
            children,
            default_child: delegation.default_child.clone(),
            review_child: delegation.review_child.clone(),
            mode: delegation.mode,
            routes: delegation.routes.clone(),
        })
    }
}

fn reject_problems(problems: &[ConfigProblem]) -> Result<()> {
    if problems.is_empty() {
        return Ok(());
    }
    Err(refuse(
        set::format_problems("invalid profile:", problems),
        vec![],
    ))
}

// Keep opaque settings in the host's plain JSON shape, not TOML's tagged date representation.
fn json_value(value: &toml::Value) -> Value {
    match value {
        toml::Value::String(value) => value.clone().into(),
        toml::Value::Integer(value) => (*value).into(),
        toml::Value::Float(value) => (*value).into(),
        toml::Value::Boolean(value) => (*value).into(),
        toml::Value::Datetime(value) => value.to_string().into(),
        toml::Value::Array(items) => Value::Array(items.iter().map(json_value).collect()),
        toml::Value::Table(table) => Value::Object(
            table
                .iter()
                .map(|(key, value)| (key.clone(), json_value(value)))
                .collect(),
        ),
    }
}

#[cfg(test)]
#[path = "resolve_tests.rs"]
mod tests;
