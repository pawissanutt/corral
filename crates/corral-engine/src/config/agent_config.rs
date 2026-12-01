use std::collections::BTreeMap;

use corral_types::ConfigProblem;
use serde::{Deserialize, Deserializer, Serialize};
use toml::Value;

use super::{Config, Job, problem};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AgentConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extends: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delegation: Option<Delegation>,
    #[serde(flatten)]
    pub settings: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delegation {
    pub children: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_child: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_child: Option<String>,
    #[serde(default)]
    pub mode: DelegationMode,
    #[serde(default)]
    pub routes: Vec<DelegationRoute>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DelegationMode {
    #[default]
    Standard,
    Proactive,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DelegationRoute {
    #[serde(rename = "match")]
    pub matches: String,
    pub kind: RouteKind,
    pub profile: String,
    #[serde(default)]
    pub strategy: RouteStrategy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteKind {
    Explore,
    Slice,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteStrategy {
    #[default]
    WhenDelegating,
    PreferChild,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Mcp {
    pub servers: BTreeMap<String, Value>,
}

impl Mcp {
    pub(super) fn is_empty(&self) -> bool {
        self.servers.is_empty()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Startup {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ask_profile: Option<String>,
}

impl Startup {
    pub(super) fn is_empty(&self) -> bool {
        self.profile.is_none() && self.build_profile.is_none() && self.ask_profile.is_none()
    }
}

pub(super) fn deserialize_configs<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BTreeMap<String, AgentConfig>, D::Error> {
    let mut configs = BTreeMap::<String, AgentConfig>::deserialize(d)?;
    let inherited: Vec<_> = configs
        .iter()
        .filter_map(|(name, child)| {
            let parent = configs.get(child.extends.as_deref()?)?;
            if parent.extends.is_some() {
                return None;
            }
            let mut settings = parent.settings.clone();
            settings.extend(child.settings.clone());
            Some((
                name.clone(),
                AgentConfig {
                    extends: child.extends.clone(),
                    mcp: child.mcp.clone().or_else(|| parent.mcp.clone()),
                    delegation: child
                        .delegation
                        .clone()
                        .or_else(|| parent.delegation.clone()),
                    settings,
                },
            ))
        })
        .collect();
    configs.extend(inherited);
    Ok(configs)
}

pub(super) fn validate(config: &Config, problems: &mut Vec<ConfigProblem>) {
    for (name, value) in &config.mcp.servers {
        validate_server(name, value, problems);
    }
    for (name, settings) in &config.configs {
        settings.validate(config, name, problems);
    }
    for (name, profile) in &config.profiles {
        profile.validate_config(name, config, problems);
    }
    for (key, name, job) in [
        ("profile", config.startup.profile.as_deref(), Job::Chat),
        (
            "build_profile",
            config
                .startup
                .build_profile
                .as_deref()
                .filter(|name| !name.is_empty()),
            Job::Session,
        ),
        (
            "ask_profile",
            config.startup.ask_profile.as_deref(),
            Job::Chat,
        ),
    ] {
        if let Some(name) = name
            && let Err(error) = config.check_job(name, job)
        {
            problems.push(problem(format!("startup.{key}"), error.to_string()));
        }
    }
}

pub(super) fn validate_server(name: &str, value: &Value, problems: &mut Vec<ConfigProblem>) {
    if !(1..=40).contains(&name.len())
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        problems.push(problem(
            format!("mcp.servers.{name}"),
            "name must match ^[A-Za-z0-9_-]{1,40}$",
        ));
    }
    if !value.is_table() {
        problems.push(problem(format!("mcp.servers.{name}"), "must be a table"));
    }
}

impl AgentConfig {
    pub(super) fn validate(&self, config: &Config, name: &str, problems: &mut Vec<ConfigProblem>) {
        let key = format!("configs.{name}");
        if let Some(parent) = &self.extends {
            let error = if name == parent {
                Some("cannot extend itself".into())
            } else {
                match config.configs.get(parent) {
                    None => Some(format!("unknown config {parent:?}")),
                    Some(config) if config.extends.is_some() => Some(format!(
                        "cannot extend {parent:?}, which itself extends another config"
                    )),
                    Some(_) => None,
                }
            };
            if let Some(error) = error {
                problems.push(problem(format!("{key}.extends"), error));
            }
        }
        if let Some(servers) = &self.mcp {
            for (index, server) in servers.iter().enumerate() {
                if !config.mcp.servers.contains_key(server) {
                    problems.push(problem(
                        format!("{key}.mcp[{index}]"),
                        format!("unknown MCP server {server:?}"),
                    ));
                }
            }
        }
        for (name, value) in &self.settings {
            if let Some(error) = settings_error(name, value) {
                problems.push(problem(format!("{key}.{name}"), error));
            }
        }
        if let Some(delegation) = &self.delegation {
            delegation.validate(config, &format!("{key}.delegation"), problems);
        }
    }
}

fn settings_error(key: &str, value: &Value) -> Option<&'static str> {
    let only = |keys: &[&str]| {
        value
            .as_table()
            .is_some_and(|table| table.keys().all(|key| keys.contains(&key.as_str())))
    };
    match key {
        "skills" | "hosted_tools" | "web" | "browser" | "lsp" | "fallback" | "bash_rules"
        | "hooks" | "background_shell" | "llama_cpp" => None,
        "build" => (!only(&["max_parallel"])).then_some("build accepts only max_parallel"),
        "explore" => (!only(&["max_turns", "timeout_secs"]))
            .then_some("explore accepts only max_turns and timeout_secs"),
        _ => Some("unknown config key"),
    }
}

impl Delegation {
    fn validate(&self, config: &Config, key: &str, problems: &mut Vec<ConfigProblem>) {
        for (index, child) in self.children.iter().enumerate() {
            let message = if !config.profiles.contains_key(child) {
                format!("unknown profile {child:?}")
            } else if config
                .resolved(child)
                .is_some_and(|resolved| resolved.kind.runs(Job::Child))
            {
                continue;
            } else {
                format!("child profile {child:?} must use a Pi harness")
            };
            problems.push(problem(format!("{key}.children[{index}]"), message));
        }
        let mut check_member = |field: &str, name: &str| {
            if !self.children.iter().any(|child| child == name) {
                problems.push(problem(
                    format!("{key}.{field}"),
                    format!("{name:?} is not in children"),
                ));
            }
        };
        for (field, name) in [
            ("default_child", &self.default_child),
            ("review_child", &self.review_child),
        ] {
            if let Some(name) = name {
                check_member(field, name);
            }
        }
        for (index, route) in self.routes.iter().enumerate() {
            if route.profile != "default" {
                check_member(&format!("routes[{index}].profile"), &route.profile);
            }
        }
        for (index, route) in self.routes.iter().enumerate() {
            if route.matches.trim().is_empty() {
                problems.push(problem(
                    format!("{key}.routes[{index}].match"),
                    "must not be blank",
                ));
            }
        }
    }
}

#[cfg(test)]
#[path = "agent_config_tests.rs"]
mod tests;
