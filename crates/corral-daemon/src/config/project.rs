//! A narrow config edit for the local owner's project registration command.
use std::path::Path;

use anyhow::{Context, Result};
use corral_engine::{Config, config::registration, refuse};
use corral_protocol::config::{
    ConfigDocument, ProjectAdd, ProjectRegistration, ProjectRegistrationStatus,
};
use toml_edit::{Array, DocumentMut, Item, Table, value};

use crate::state::Shared;

pub(crate) fn add(shared: &Shared, request: ProjectAdd) -> Result<ProjectRegistration> {
    let (result, candidate) = prepare(shared.root(), super::get(shared)?, request)?;
    if let Some(candidate) = candidate {
        super::save(shared, candidate, Some(&result.key))?;
    }
    Ok(result)
}

fn prepare(
    root: &Path,
    mut document: ConfigDocument,
    request: ProjectAdd,
) -> Result<(ProjectRegistration, Option<ConfigDocument>)> {
    let config =
        Config::parse(&document.toml).map_err(|problem| super::config_problems(vec![problem]))?;
    let repo = registration::checkout(root, Path::new(&request.path))
        .map_err(|error| refuse(format!("{error:#}"), vec![]))?;
    let key = request.key;
    let path = repo
        .to_str()
        .context("canonical project path must be UTF-8")?
        .to_owned();
    if let Some(existing) = config.projects.get(&key) {
        let existing_path = root.join(&existing.path);
        if existing_path.canonicalize().ok().as_ref() != Some(&repo) {
            return Err(refuse(
                format!(
                    "project key {key:?} is already registered at {}; choose a different key",
                    existing_path.display()
                ),
                vec![],
            ));
        }
        let effective = config.effective_project(&key)?;
        return Ok((
            ProjectRegistration {
                status: ProjectRegistrationStatus::AlreadyRegistered,
                key,
                path,
                base: registration::local_base(&repo, effective.base.as_deref()).ok(),
                gate: effective.gate,
                reviewer: effective.reviewer,
                profile: effective.profile,
                auto_dispatch: effective.auto_dispatch,
                auto_land: effective.auto_land,
            },
            None,
        ));
    }
    if let Some((existing_key, _)) = config
        .projects
        .iter()
        .find(|(_, existing)| root.join(&existing.path).canonicalize().ok().as_ref() == Some(&repo))
    {
        return Err(refuse(
            format!(
                "checkout {path:?} is already registered as project {existing_key:?}; use that key"
            ),
            vec![],
        ));
    }
    // Do not make an invalid saved policy (for example an automation rule referring
    // to this missing key) become active as a side effect of adding a project.
    let problems = config.validate(root);
    if !problems.is_empty() {
        return Err(super::config_problems(problems).into());
    }
    // A saved config revision rebuilds activated System Maps, including the new project
    // when the board map is open. Registration must not start an executable provider.
    if let Some((name, _)) = config.extensions.iter().find(|(_, extension)| {
        extension.enabled
            && extension.facts.is_some()
            && (extension.includes_project(&key)
                || config
                    .projects
                    .keys()
                    .any(|key| extension.includes_project(key)))
    }) {
        return Err(refuse(
            format!(
                "saving may run the enabled Facts provider {name:?}; ask the owner to register in Settings after reviewing that provider"
            ),
            vec![],
        ));
    }
    let defaults = config.project_defaults();
    let base =
        registration::local_base(&repo, request.base.as_deref().or(defaults.base.as_deref()))
            .map_err(|error| refuse(format!("{error:#}"), vec![]))?;

    let mut draft: DocumentMut = document
        .toml
        .parse()
        .context("parse saved TOML for project registration")?;
    let projects = draft.entry("projects").or_insert_with(|| {
        let mut table = Table::new();
        table.set_implicit(true);
        Item::Table(table)
    });
    let projects = projects
        .as_table_like_mut()
        .context("projects must be a table")?;
    let mut project = Table::new();
    let stored_path = repo.strip_prefix(root).unwrap_or(&repo);
    project["path"] = value(if stored_path.as_os_str().is_empty() {
        "."
    } else {
        stored_path.to_str().context("project path must be UTF-8")?
    });
    for (field, setting) in [
        ("base", &request.base),
        ("reviewer", &request.reviewer),
        ("profile", &request.profile),
    ] {
        if let Some(setting) = setting {
            project[field] = value(setting.as_str());
        }
    }
    if !request.gate.is_empty() {
        project["gate"] = value(request.gate.iter().map(String::as_str).collect::<Array>());
    }
    projects.insert(&key, Item::Table(project));
    document.toml = draft.to_string();
    Ok((
        ProjectRegistration {
            status: ProjectRegistrationStatus::Added,
            key,
            path,
            base: Some(base),
            gate: request.gate,
            reviewer: request.reviewer,
            profile: request.profile.or(defaults.profile),
            auto_dispatch: defaults.auto_dispatch,
            auto_land: defaults.auto_land,
        },
        Some(document),
    ))
}

#[cfg(test)]
#[path = "project_tests.rs"]
mod tests;
