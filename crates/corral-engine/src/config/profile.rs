use std::collections::BTreeMap;

use corral_types::ConfigProblem;
use serde::{Deserialize, Serialize};

use super::{Config, Harness, HarnessKind, problem};
use crate::error::refuse;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Profile {
    pub harness: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub args: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<Vec<ModelSelector>>,
    /// Optional adapter-owned ACP session mode ID.
    #[serde(rename = "mode", skip_serializing_if = "Option::is_none")]
    pub acp_mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extends: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_tier: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<String>,
}

pub(super) fn apply_extends(profiles: &mut BTreeMap<String, Profile>) {
    let inherited: Vec<_> = profiles
        .iter()
        .filter_map(|(name, child)| {
            let parent = profiles.get(child.extends.as_deref()?)?;
            if parent.extends.is_some() {
                return None;
            }
            let mut child = child.clone();
            if child.harness.is_empty() {
                child.harness.clone_from(&parent.harness);
            }
            if child.args.is_empty() {
                child.args.clone_from(&parent.args);
            }
            child.model = child.model.or_else(|| parent.model.clone());
            child.effort = child.effort.or_else(|| parent.effort.clone());
            child.acp_mode = child.acp_mode.or_else(|| parent.acp_mode.clone());
            child.fallback = child.fallback.or_else(|| parent.fallback.clone());
            child.service_tier = child.service_tier.or_else(|| parent.service_tier.clone());
            child.config = child.config.or_else(|| parent.config.clone());
            Some((name.clone(), child))
        })
        .collect();
    profiles.extend(inherited);
}

pub(super) fn extends_problems(profiles: &BTreeMap<String, Profile>) -> Vec<ConfigProblem> {
    profiles
        .iter()
        .filter_map(|(name, profile)| profile.extends_problem(name, profiles))
        .collect()
}

/// An exact Pi model selector. Pi owns provider and catalog validation.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct ModelSelector(String);

impl ModelSelector {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for ModelSelector {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value
            .split_once('/')
            .is_none_or(|(provider, model)| provider.is_empty() || model.is_empty())
            || value.contains(|ch: char| ch.is_whitespace() || ch == '\0')
        {
            return Err("expected an exact provider/model selector without whitespace or NUL");
        }
        Ok(Self(value))
    }
}

impl Profile {
    pub(super) fn extends_problem(
        &self,
        name: &str,
        profiles: &BTreeMap<String, Profile>,
    ) -> Option<ConfigProblem> {
        let parent = self.extends.as_deref()?;
        let message = if name == parent {
            "cannot extend itself".into()
        } else {
            match profiles.get(parent) {
                None => format!("unknown profile {parent:?}"),
                Some(profile) if profile.extends.is_some() => {
                    format!("cannot extend {parent:?}, which itself extends another profile")
                }
                Some(_) => return None,
            }
        };
        Some(problem(format!("profiles.{name}.extends"), message))
    }

    pub(super) fn validate_config(
        &self,
        name: &str,
        config: &Config,
        problems: &mut Vec<ConfigProblem>,
    ) {
        let Some(config_name) = &self.config else {
            return;
        };
        let key = format!("profiles.{name}.config");
        if self.kind(config.harnesses.get(&self.harness)) != HarnessKind::Pi {
            problems.push(problem(
                &key,
                "config is only supported by Pi harness profiles",
            ));
        }
        if !config.configs.contains_key(config_name) {
            problems.push(problem(key, format!("unknown config {config_name:?}")));
        }
    }

    pub(crate) fn fallback_args(&self) -> Vec<&str> {
        match &self.fallback {
            Some(list) if list.is_empty() => vec!["--no-fallback"],
            Some(list) => list
                .iter()
                .flat_map(|selector| ["--fallback", selector.as_str()])
                .collect(),
            None => Vec::new(),
        }
    }

    pub(super) fn fallback_harness_error(
        &self,
        harness: Option<&Harness>,
        harness_name: &str,
    ) -> Option<&'static str> {
        (self.fallback.is_some()
            && harness.is_none_or(|harness| harness.kind(harness_name) != HarnessKind::Pi))
        .then_some("fallback is only supported by the Pi harness")
    }

    pub(crate) fn kind(&self, harness: Option<&Harness>) -> HarnessKind {
        if self.acp_mode.is_some() {
            HarnessKind::Acp
        } else {
            // Unknown harnesses are diagnosed separately; they cannot opt into Pi jobs.
            harness.map_or(HarnessKind::Command, |harness| harness.kind(&self.harness))
        }
    }

    pub(crate) fn uses_acp(&self, harness: Option<&Harness>) -> bool {
        self.kind(harness) == HarnessKind::Acp
    }

    pub(crate) fn reject_acp_launch(&self, harness: Option<&Harness>) -> anyhow::Result<()> {
        if self.uses_acp(harness) {
            return Err(refuse(
                "ACP profiles cannot start through the legacy launcher; use a legacy profile",
                vec![],
            ));
        }
        Ok(())
    }

    pub(super) fn validate_on_load(
        &self,
        name: &str,
        harness: Option<&Harness>,
        problems: &mut Vec<ConfigProblem>,
    ) {
        if self.uses_acp(harness) {
            self.validate(name, harness, problems);
        } else {
            self.validate_service_tier(name, harness, problems);
        }
    }

    fn validate_service_tier(
        &self,
        name: &str,
        harness: Option<&Harness>,
        problems: &mut Vec<ConfigProblem>,
    ) {
        let Some(tier) = self.service_tier.as_deref() else {
            return;
        };
        let error = if self.kind(harness) != HarnessKind::Pi {
            "service_tier is only supported by Pi harness profiles"
        } else if !matches!(tier, "default" | "priority") {
            "must be default or priority"
        } else if tier == "priority"
            && self
                .model
                .as_deref()
                .is_none_or(|model| !model.starts_with("openai-codex/"))
        {
            "priority requires a model starting with openai-codex/"
        } else {
            return;
        };
        problems.push(problem(format!("profiles.{name}.service_tier"), error));
    }

    pub(super) fn validate(
        &self,
        name: &str,
        harness: Option<&Harness>,
        problems: &mut Vec<ConfigProblem>,
    ) {
        let acp = harness.is_some_and(|harness| harness.kind(&self.harness) == HarnessKind::Acp);
        if acp {
            if !self.args.is_empty() {
                problems.push(problem(
                    format!("profiles.{name}.args"),
                    "not supported by ACP profiles; use acp_argv for host arguments",
                ));
            }
            if self.fallback.is_some() {
                problems.push(problem(
                    format!("profiles.{name}.fallback"),
                    "not supported by ACP profiles",
                ));
            }
        } else if let Some(harness) = harness {
            if self.model.is_some() && harness.model_flag.is_none() {
                problems.push(problem(
                    format!("profiles.{name}.model"),
                    "harness has no model_flag",
                ));
            }
            if self.effort.is_some() && harness.effort_flag.is_none() {
                problems.push(problem(
                    format!("profiles.{name}.effort"),
                    "harness has no effort_flag",
                ));
            }
        } else {
            problems.push(problem(
                format!("profiles.{name}.harness"),
                format!("unknown harness {:?}", self.harness),
            ));
        }
        if !acp {
            if let Some(error) = self.fallback_harness_error(harness, &self.harness) {
                problems.push(problem(format!("profiles.{name}.fallback"), error));
            }
            if self.acp_mode.is_some() {
                problems.push(problem(
                    format!("profiles.{name}.mode"),
                    "requires an ACP harness",
                ));
            }
        }
        self.validate_service_tier(name, harness, problems);
        for (key, invalid) in [
            (
                "args",
                !acp && self.args.iter().any(|arg| arg.contains('\0')),
            ),
            (
                "model",
                self.model.as_ref().is_some_and(|arg| arg.contains('\0')),
            ),
            (
                "effort",
                self.effort.as_ref().is_some_and(|arg| arg.contains('\0')),
            ),
            (
                "mode",
                acp && self
                    .acp_mode
                    .as_ref()
                    .is_some_and(|mode| mode.contains('\0')),
            ),
        ] {
            if invalid {
                problems.push(problem(format!("profiles.{name}.{key}"), "contains NUL"));
            }
        }
    }
}
