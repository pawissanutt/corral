use std::{io::Write, path::Path};

use anyhow::{Context, Result, ensure};
use clap::{Subcommand, ValueEnum};
use corral_engine::{Config, config::ResolvedProfile};

use crate::output::Output;

#[derive(Subcommand)]
pub(crate) enum Command {
    /// Resolve a workspace profile or a configured startup default.
    Resolve {
        #[arg(required_unless_present = "startup", value_name = "NAME")]
        name: Option<String>,
        #[arg(long, value_enum, conflicts_with = "name")]
        startup: Option<StartupTarget>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub(crate) enum StartupTarget {
    Terminal,
    Build,
    Ask,
}

pub(crate) fn run(command: Command, out: &mut Output<'_>) -> Result<u8> {
    let root = out
        .root
        .context("profiles resolve requires an explicit --root")?;
    let profile = resolve(root, command)?;
    out.value(&profile, |out, profile| match profile {
        Some(profile) => writeln!(
            out,
            "{} ({}, {})",
            profile.name, profile.harness, profile.digest
        ),
        None => writeln!(out, "null"),
    })?;
    Ok(0)
}

fn resolve(root: &Path, command: Command) -> Result<Option<ResolvedProfile>> {
    ensure!(
        !root.as_os_str().is_empty(),
        "profiles resolve requires a workspace root"
    );
    let root = root
        .canonicalize()
        .context("resolve workspace root for profiles resolve")?;
    let config = Config::load(&root.join(".corral-next/corral.toml"))?;
    let Command::Resolve { name, startup } = command;
    let name = match startup {
        Some(StartupTarget::Terminal) => config.startup.profile.as_deref(),
        Some(StartupTarget::Build) => config
            .startup
            .build_profile
            .as_deref()
            .or(config.startup.profile.as_deref())
            .filter(|name| !name.is_empty()),
        Some(StartupTarget::Ask) => config.startup.ask_profile.as_deref(),
        None => name.as_deref(),
    };
    name.map(|name| config.resolve_profile(name)).transpose()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use clap::Parser;

    use super::*;
    use crate::args::{Cli, Command as CliCommand};

    #[test]
    fn startup_build_inherits_only_when_unset() {
        let root = tempfile::tempdir().unwrap();
        let state = root.path().join(".corral-next");
        fs::create_dir(&state).unwrap();
        let resolve_build = || {
            let cli = Cli::try_parse_from([
                "corral-next",
                "--root",
                root.path().to_str().unwrap(),
                "profiles",
                "resolve",
                "--startup",
                "build",
                "--json",
            ])
            .unwrap();
            let CliCommand::Profiles(command) = cli.command else {
                unreachable!()
            };
            serde_json::to_value(resolve(cli.root.as_deref().unwrap(), command).unwrap()).unwrap()
        };
        let path = state.join("corral.toml");
        fs::write(&path, "[startup]\nprofile = 'pi'\n").unwrap();
        assert_eq!(resolve_build()["name"], "pi");

        fs::write(&path, "[startup]\nprofile = 'pi'\nbuild_profile = ''\n").unwrap();
        assert!(resolve_build().is_null());
    }
}
