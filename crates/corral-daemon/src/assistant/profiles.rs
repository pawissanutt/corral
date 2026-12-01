//! Workspace profile selection for owner and automated chats.
use super::*;
use corral_engine::{
    config::set::{self, ConfigFile},
    pi_startup,
};

/// Built-ins alone do not opt a workspace into chats.
pub(crate) fn configured(shared: &Shared) -> Result<bool> {
    let files = set::read(&shared.root().join(crate::STATE_DIR))?;
    configured_in(&set::parse(&files)?, &files)
}

pub(crate) fn configured_in(config: &Config, files: &[ConfigFile]) -> Result<bool> {
    let is_pi = |name| {
        config
            .resolved(name)
            .is_some_and(|profile| profile.kind == HarnessKind::Pi)
    };
    if config.defaults.profile.as_deref().is_some_and(is_pi) {
        return Ok(true);
    }
    let profiles = set::lookup(files, "profiles").map_err(|problems| {
        anyhow::anyhow!(set::format_problems("configuration problems:", &problems))
    })?;
    Ok(profiles
        .as_ref()
        .and_then(|entry| entry.value.as_object())
        .is_some_and(|profiles| profiles.keys().any(|name| is_pi(name))))
}

pub(super) fn load_config(shared: &Shared) -> Result<Config> {
    Config::load(&shared.root().join(crate::STATE_DIR).join("corral.toml"))
}

pub(crate) fn config(shared: &Shared) -> Result<Config> {
    if !configured(shared)? {
        return Err(refuse(
            "chat requires a configured Pi harness or profile in corral.toml",
            vec![],
        ));
    }
    load_config(shared)
}

pub(crate) fn profile<'a>(
    config: &'a Config,
    name: &str,
) -> Result<(
    &'a corral_engine::config::Harness,
    &'a corral_engine::config::Profile,
)> {
    let resolved = config
        .profiles
        .get_key_value(name)
        .and_then(|(name, _)| config.resolved(name));
    match resolved {
        Some(resolved) if resolved.kind == HarnessKind::Pi => {
            Ok((resolved.harness, resolved.profile))
        }
        Some(resolved) if resolved.kind == HarnessKind::Acp => {
            Err(refuse("ACP chat profiles are not supported", vec![]))
        }
        _ => Err(refuse(
            format!("chat profile {name:?} must use the Pi harness"),
            vec![],
        )),
    }
}

pub(super) fn resolve_chat_profile(config: &Config, name: &str) -> Result<ResolvedProfile> {
    profile(config, name)?;
    config.resolve_profile(name)
}

pub(super) fn snapshot(config: &Config, name: &str) -> Result<Value> {
    serde_json::to_value(resolve_chat_profile(config, name)?).context("record chat profile")
}

fn legacy_default_profile(config: &Config) -> &str {
    let is_pi = |name: &str| {
        config
            .resolved(name)
            .is_some_and(|resolved| resolved.kind == HarnessKind::Pi)
    };
    if let Some(name) = config
        .defaults
        .profile
        .as_deref()
        .filter(|name| is_pi(name))
    {
        name
    } else {
        config
            .profiles
            .iter()
            .find(|(name, p)| {
                is_pi(name)
                    && (*name != "pi"
                        || p.model.is_some()
                        || p.effort.is_some()
                        || !p.args.is_empty()
                        || p.fallback
                            .as_ref()
                            .is_some_and(|fallback| !fallback.is_empty()))
            })
            .map_or("pi", |(name, _)| name.as_str())
    }
}

fn saved_default_profile<'a>(shared: &Shared, config: &'a Config) -> Option<&'a str> {
    let name = pi_startup::read_ask_profile(shared.root()).ok().flatten()?;
    // A deleted or repurposed profile must not strand new conversations.
    profile(config, &name).ok()?;
    config
        .profiles
        .get_key_value(&name)
        .map(|(name, _)| name.as_str())
}

pub(crate) fn default_profile<'a>(shared: &Shared, config: &'a Config) -> &'a str {
    saved_default_profile(shared, config).unwrap_or_else(|| legacy_default_profile(config))
}
