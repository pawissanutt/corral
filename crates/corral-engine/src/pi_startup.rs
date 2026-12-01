//! Startup profile preferences in the workspace configuration set.
use std::path::Path;

use anyhow::{Context, Result};
use serde::Serialize;
use toml_edit::DocumentMut;

use crate::{
    Config,
    config::{
        Job,
        set::{self, FileChange},
    },
    pi_preferences::set_string,
};

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Preference {
    pub revision: String,
    pub profile: Option<String>,
}

fn read_config(root: &Path) -> Result<(String, Config)> {
    let files = set::read(&root.join(".corral-next"))?;
    Ok((set::revision(&files), set::parse(&files)?))
}

pub fn read(root: &Path) -> Result<Preference> {
    let (revision, config) = read_config(root)?;
    if let Some(profile) = &config.startup.profile {
        config
            .check_job(profile, Job::Chat)
            .context("startup.profile")?;
    }
    Ok(Preference {
        revision,
        profile: config.startup.profile,
    })
}

pub fn save(root: &Path, expected: &str, profile: Option<String>) -> Result<Preference> {
    let (revision, _) = update(root, expected, "profile", profile.as_deref())?;
    Ok(Preference { revision, profile })
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct AppStartup {
    pub revision: String,
    pub ask_profile: Option<String>,
    pub build_profile: Option<String>,
    pub build_inherited: bool,
    pub ask_problem: Option<&'static str>,
    pub build_problem: Option<&'static str>,
}

pub enum AppStartupChange {
    AskProfile(Option<String>),
    BuildProfile(Option<String>),
}

pub fn read_ask_profile(root: &Path) -> Result<Option<String>> {
    let (_, config) = read_config(root)?;
    if let Some(profile) = &config.startup.ask_profile {
        config
            .check_job(profile, Job::Chat)
            .context("startup.ask_profile")?;
    }
    Ok(config.startup.ask_profile)
}

fn app_values(revision: String, config: Config) -> AppStartup {
    let startup = &config.startup;
    let mut values = AppStartup {
        revision,
        build_inherited: startup.build_profile.is_none(),
        ..Default::default()
    };
    if let Some(name) = &startup.ask_profile {
        if config.check_job(name, Job::Chat).is_ok() {
            values.ask_profile = Some(name.clone());
        } else {
            values.ask_problem = Some("startup.ask_profile must name a profile that can run chat");
        }
    }
    if let Some(name) = startup.build_profile.as_ref().or(startup.profile.as_ref())
        && !name.is_empty()
    {
        if config.check_job(name, Job::Session).is_ok() {
            values.build_profile = Some(name.clone());
        } else {
            values.build_problem = Some("Build startup must name a profile that can run a session");
        }
    }
    values
}

pub fn read_app(root: &Path) -> Result<AppStartup> {
    let (revision, config) = read_config(root)?;
    Ok(app_values(revision, config))
}

pub fn save_app(root: &Path, expected: &str, change: AppStartupChange) -> Result<AppStartup> {
    let (key, value) = match &change {
        AppStartupChange::AskProfile(name) => ("ask_profile", name.as_deref()),
        // An absent build_profile inherits the terminal default; an empty one clears it.
        AppStartupChange::BuildProfile(name) => {
            ("build_profile", Some(name.as_deref().unwrap_or_default()))
        }
    };
    let (revision, config) = update(root, expected, key, value)?;
    Ok(app_values(revision, config))
}

fn update(root: &Path, expected: &str, key: &str, value: Option<&str>) -> Result<(String, Config)> {
    let state = root.join(".corral-next");
    let files = set::read(&state)?;
    if set::revision(&files) != expected {
        return Err(set::StaleRevision.into());
    }
    let lookup = |key: &str| {
        set::lookup(&files, key).map_err(|problems| {
            anyhow::anyhow!(set::format_problems("configuration problems:", &problems))
        })
    };
    // A startup table may itself span files. Keep an existing value in its own file.
    let owner = lookup(&format!("startup.{key}"))?.or(lookup("startup")?);
    let name = owner.map_or("corral.toml", |owner| owner.file);
    let text = files
        .iter()
        .find(|file| file.name == name)
        .map_or("", |file| file.text.as_str());
    let mut doc: DocumentMut = text.parse().with_context(|| format!("parse {name}"))?;
    set_string(&mut doc, "startup", key, value)?;
    let changes = [FileChange {
        name: name.into(),
        text: Some(doc.to_string()),
    }];
    let candidate = set::apply_changes(&files, &changes)?;
    let revision = set::write(&state, expected, &changes)?;
    Ok((revision, set::parse(&candidate)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn app_startup_inherits_and_clears_build_and_validates_profile_kinds() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let state = root.join(".corral-next");
        fs::create_dir(&state)?;
        let path = state.join("corral.toml");
        fs::write(&path, "[startup]\nprofile = 'pi' # keep\n")?;
        let before = read_app(root)?;
        assert!(before.build_inherited);
        assert_eq!(before.build_profile.as_deref(), Some("pi"));
        for change in [
            AppStartupChange::AskProfile(Some("generic".into())),
            AppStartupChange::BuildProfile(Some("generic".into())),
        ] {
            assert!(save_app(root, &before.revision, change).is_err());
        }
        let ask = save_app(
            root,
            &before.revision,
            AppStartupChange::AskProfile(Some("pi".into())),
        )?;
        assert_eq!(ask.ask_profile.as_deref(), Some("pi"));
        let build = save_app(root, &ask.revision, AppStartupChange::BuildProfile(None))?;
        assert!(!build.build_inherited);
        assert!(build.build_profile.is_none());
        assert_eq!(build.ask_profile.as_deref(), Some("pi"));
        assert!(fs::read_to_string(&path)?.contains("profile = 'pi' # keep"));
        let cleared = save_app(root, &build.revision, AppStartupChange::AskProfile(None))?;
        assert!(cleared.ask_problem.is_none() && cleared.ask_profile.is_none());
        assert_eq!(cleared, read_app(root)?);
        Ok(())
    }

    #[test]
    fn concurrent_saves_do_not_lose_a_write() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let state = temp.path().join(".corral-next");
        fs::create_dir(&state)?;
        fs::write(
            state.join("corral.toml"),
            "[profiles.other]\nharness = 'pi'\n",
        )?;
        let revision = read(temp.path())?.revision;
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let handles: Vec<_> = ["pi", "other"]
                .into_iter()
                .map(|name| {
                    let barrier = &barrier;
                    let revision = &revision;
                    let root = temp.path();
                    scope.spawn(move || {
                        barrier.wait();
                        save(root, revision, Some(name.to_owned()))
                    })
                })
                .collect();
            let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
            assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
            let error = results.iter().find_map(|r| r.as_ref().err()).unwrap();
            assert!(
                error.to_string().contains("being saved") || error.is::<set::StaleRevision>(),
                "{error}"
            );
            let winner = results.into_iter().find_map(Result::ok).unwrap();
            assert_eq!(read(temp.path()).unwrap(), winner);
        });
        Ok(())
    }

    #[test]
    fn startup_edits_only_the_profile_and_refuses_stale_or_unsafe_writes() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let state = temp.path().join(".corral-next");
        fs::create_dir(&state)?;
        let path = state.join("corral.toml");
        let read = || read(temp.path());
        let write = |revision: String, profile: Option<&str>| {
            save(temp.path(), &revision, profile.map(str::to_owned))
        };
        let missing = read()?;
        assert_eq!(missing.profile, None);
        let created = write(missing.revision, Some("pi"))?;
        assert_eq!(created, read()?);
        fs::write(&path, "[limits]\nrunning = 7 # keep\n")?;
        let fragment = state.join("config/startup.toml");
        fs::create_dir(state.join("config"))?;
        fs::write(
            &fragment,
            "[startup]\nprofile = 'pi' # note\nask_profile = 'pi'\n[profiles.other]\nharness = 'pi'\n",
        )?;
        assert!(write(created.revision, None).is_err());
        let current = read()?;
        assert!(write(current.revision.clone(), Some("unknown")).is_err());
        assert!(write(current.revision.clone(), Some("generic")).is_err());
        let saved = write(current.revision, Some("other"))?;
        assert_eq!(saved, read()?);
        assert!(fs::read_to_string(&fragment)?.contains("profile = \"other\" # note"));
        assert_eq!(write(saved.revision, None)?.profile, None);
        assert!(fs::read_to_string(&fragment)?.contains("ask_profile = 'pi'"));
        assert_eq!(fs::read_to_string(&path)?, "[limits]\nrunning = 7 # keep\n");
        fs::remove_file(&path)?;
        symlink("missing-target", &path)?;
        assert!(read().is_err());
        fs::remove_file(&path)?;
        let moved = temp.path().join("elsewhere");
        fs::rename(&state, &moved)?;
        symlink(&moved, &state)?;
        assert!(read().is_err());
        assert!(write("missing".into(), Some("pi")).is_err());
        assert!(!moved.join("corral.toml").exists());
        Ok(())
    }
}
