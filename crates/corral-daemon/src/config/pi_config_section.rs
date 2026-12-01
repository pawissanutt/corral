//! Retarget narrow Pi settings edits without merging away the authored TOML.
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use corral_engine::{
    Config,
    config::set::{self, ConfigFile, FileChange},
};
use toml_edit::{DocumentMut, Item, Table, TableLike, Value};

pub(in crate::config) struct Settings {
    state: PathBuf,
    files: Vec<ConfigFile>,
    config: Config,
    name: String,
}

impl Settings {
    pub fn read(root: &Path, name: &str) -> Result<Self> {
        ensure!(!name.is_empty(), "Choose a config");
        let state = root.join(crate::STATE_DIR);
        let files = set::read(&state)?;
        let config =
            set::parse(&files).map_err(|_| anyhow::anyhow!("Check Settings → Configuration"))?;
        ensure!(config.configs.contains_key(name), "Choose a config");
        Ok(Self {
            state,
            files,
            config,
            name: name.into(),
        })
    }

    pub fn revision(&self) -> String {
        set::revision(&self.files)
    }

    pub fn section(&self, section: &str) -> Result<Option<&toml::Table>> {
        self.config
            .configs
            .get(&self.name)
            .context("Choose a config")?
            .settings
            .get(section)
            .map(|item| {
                item.as_table()
                    .with_context(|| format!("{section} must be a table"))
            })
            .transpose()
    }

    pub fn check_revision(&self, expected: &str) -> Result<()> {
        if self.revision() != expected {
            return Err(set::StaleRevision.into());
        }
        Ok(())
    }

    pub fn write_fields(
        &self,
        expected: &str,
        section: &str,
        fields: impl IntoIterator<Item = (&'static str, Option<Value>)>,
    ) -> Result<String> {
        self.check_revision(expected)?;
        let mut fields = fields.into_iter().peekable();
        if fields.peek().is_none() {
            return set::write(&self.state, expected, &[]);
        }
        let mut docs: Vec<DocumentMut> = self
            .files
            .iter()
            .map(|file| {
                file.text
                    .parse()
                    .with_context(|| format!("parse {} for editing", file.name))
            })
            .collect::<Result<_>>()?;
        let path = ["configs", self.name.as_str(), section];
        let section_owner = docs
            .iter()
            .position(|doc| table_at(doc.as_table(), &path).is_some());
        let owner = section_owner
            .or_else(|| {
                docs.iter()
                    .position(|doc| table_at(doc.as_table(), &path[..2]).is_some())
            })
            .context("Choose a config")?;

        if section_owner.is_none() {
            // The settings key is inherited whole. Materialize its effective table in
            // the child before editing, not the parent's table or just one of its fields.
            let mut table = Table::new();
            if let Some(inherited) = self.section(section)? {
                let text = toml::to_string(inherited).context("encode inherited Pi settings")?;
                table = text
                    .parse::<DocumentMut>()
                    .context("copy inherited Pi settings")?
                    .into_table();
            }
            table_at_mut(docs[owner].as_table_mut(), &path[..2])?
                .insert(section, Item::Table(table));
        }
        for (key, value) in fields {
            let owner = docs
                .iter()
                .position(|doc| {
                    table_at(doc.as_table(), &path).is_some_and(|table| table.contains_key(key))
                })
                .unwrap_or(owner);
            let item = table_at_mut(docs[owner].as_table_mut(), &path[..2])?
                .get_mut(section)
                .context("missing Pi config section")?;
            let table = item
                .as_table_like_mut()
                .context("Pi config section must be a table")?;
            if let Some(mut value) = value {
                if let Some(old) = table.get(key).and_then(Item::as_value) {
                    *value.decor_mut() = old.decor().clone();
                }
                table.insert(key, Item::Value(value));
            } else {
                table.remove(key);
                if table.is_empty() {
                    // An empty authored section still masks an inherited section.
                    if let Some(table) = item.as_table_mut() {
                        table.set_dotted(false);
                        table.set_implicit(false);
                    } else if let Some(table) = item.as_inline_table_mut() {
                        table.set_dotted(false);
                    }
                }
            }
        }
        let changes: Vec<_> = self
            .files
            .iter()
            .zip(docs)
            .filter_map(|(file, doc)| {
                let text = doc.to_string();
                (text != file.text).then(|| FileChange {
                    name: file.name.clone(),
                    text: Some(text),
                })
            })
            .collect();
        set::write(&self.state, expected, &changes)
    }
}

fn table_at<'a>(mut table: &'a dyn TableLike, path: &[&str]) -> Option<&'a dyn TableLike> {
    for key in path {
        table = table.get(key)?.as_table_like()?;
    }
    Some(table)
}

fn table_at_mut<'a>(
    mut table: &'a mut dyn TableLike,
    path: &[&str],
) -> Result<&'a mut dyn TableLike> {
    for key in path {
        table = table
            .get_mut(key)
            .and_then(Item::as_table_like_mut)
            .context("Pi config section must be a table")?;
    }
    Ok(table)
}
