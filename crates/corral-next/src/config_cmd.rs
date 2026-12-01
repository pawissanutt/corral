use std::{io::Write, path::Path};

use anyhow::Result;
use corral_engine::{Config, config::set};
use serde_json::json;

use crate::{args::ConfigCommand, output::Output};

pub(crate) fn checked_config(root: &Path) -> Result<Config> {
    let files = set::read(&root.join(".corral-next"))?;
    Config::check_files(root, &files).map_err(|problems| {
        anyhow::anyhow!(set::format_problems("configuration problems:", &problems))
    })
}

pub(crate) fn run(root: &Path, command: ConfigCommand, out: &mut Output<'_>) -> Result<u8> {
    let lookup = |key: &str| {
        let files = set::read(&root.join(".corral-next"))?;
        set::lookup(&files, key)
            .map(|value| value.map(|found| (found.file.to_owned(), found.value)))
            .map_err(|problems| {
                anyhow::anyhow!(set::format_problems("configuration problems:", &problems))
            })
    };
    match command {
        ConfigCommand::Check => {
            let config = checked_config(root)?;
            out.value(&config, |out, _| writeln!(out, "Configuration is valid"))?;
        }
        ConfigCommand::Where { key } => {
            let Some((file, _)) = lookup(&key)? else {
                return Ok(1);
            };
            out.value(&json!({ "key": key, "file": file }), |out, _| {
                writeln!(out, "{file}")
            })?;
        }
        ConfigCommand::Get { key } => {
            let value = lookup(&key)?.map(|(_, value)| value);
            out.value(&value, |out, value| match value {
                Some(value) => writeln!(out, "{value}"),
                None => writeln!(out, "null"),
            })?;
        }
    }
    Ok(0)
}
