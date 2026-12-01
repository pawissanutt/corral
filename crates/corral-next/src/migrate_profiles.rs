use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path::Path,
};

use anyhow::{Context, Result, bail, ensure};
use corral_engine::{
    Config,
    config::{
        ConfigFile, HarnessKind, Profile,
        set::{self, FileChange},
    },
};
use serde::Serialize;
use toml_edit::{Array, ArrayOfTables, DocumentMut, Item, Key, Table, TableLike, Value, value};

use crate::output::Output;

const MAIN: &str = "corral.toml";
const CONFIGS: &str = "config/configs.toml";
const MCP: &str = "config/mcp.toml";
const SETTINGS: &[&str] = &[
    "skills",
    "hosted_tools",
    "web",
    "browser",
    "lsp",
    "fallback",
    "bash_rules",
    "hooks",
    "background_shell",
    "llama_cpp",
];

pub(crate) fn run(
    root: &Path,
    write: bool,
    expert_provider: Option<&str>,
    out: &mut Output<'_>,
) -> Result<u8> {
    let state = root.join(".corral-next");
    let files = set::read(&state)?;
    let legacy_text = set::read_legacy_pi(&state)?;
    let legacy = legacy_text
        .as_deref()
        .map(|text| {
            // Parser diagnostics can quote settings containing credentials.
            text.parse::<DocumentMut>()
                .map_err(|_| anyhow::anyhow!("pi.toml contains invalid TOML"))
        })
        .transpose()?;
    let mut docs = Documents::read(&files)?;
    let mut plan = Plan::default();
    docs.rename_mode(&mut plan)?;
    let before = set::parse(&docs.snapshot(&files)?)?;
    if let Some(legacy) = legacy.as_ref() {
        migrate_pi(&mut docs, legacy, &before, expert_provider, &mut plan)?;
        plan.archive_pi = true;
    }
    let changes = docs.changes(&files);
    let candidate = set::apply_changes(&files, &changes)?;
    let after = if plan.archive_pi {
        set::check_migration(root, &candidate)
    } else {
        Config::check_files(root, &candidate)
    }
    .map_err(|problems| {
        anyhow::anyhow!(set::format_problems("configuration problems:", &problems))
    })?;
    plan.record_profiles(&before, &after);
    plan.files = changes.iter().map(|change| change.name.clone()).collect();
    if write && (!changes.is_empty() || plan.archive_pi) {
        let revision = set::revision(&files);
        if let Some(legacy_text) = legacy_text.as_deref() {
            set::write_migration(&state, &revision, &changes, legacy_text)?;
        } else {
            set::write(&state, &revision, &changes)?;
        }
        plan.written = true;
    }
    out.value(&plan, |out, plan| {
        for (name, profile) in &plan.profiles {
            writeln!(
                out,
                "before {name}: {}",
                ProfileLine::render(profile.before.as_ref())
            )?;
            writeln!(
                out,
                "after  {name}: {}",
                ProfileLine::render(profile.after.as_ref())
            )?;
        }
        for note in &plan.notes {
            writeln!(out, "{note}")?;
        }
        for file in &plan.files {
            writeln!(
                out,
                "{} {file}",
                if plan.written { "Wrote" } else { "Would write" }
            )?;
        }
        if plan.archive_pi {
            writeln!(
                out,
                "{} pi.toml to pi.toml.migrated",
                if plan.written {
                    "Renamed"
                } else {
                    "Would rename"
                }
            )?;
        } else if plan.files.is_empty() {
            writeln!(out, "No legacy settings to migrate")?;
        }
        Ok(())
    })?;
    Ok(0)
}

#[derive(Default, Serialize)]
struct Plan {
    profiles: BTreeMap<String, ProfileChange>,
    notes: Vec<String>,
    files: Vec<String>,
    archive_pi: bool,
    written: bool,
}

impl Plan {
    fn record_profiles(&mut self, before: &Config, after: &Config) {
        for (name, profile) in &before.profiles {
            self.profiles
                .entry(format!("profiles.{name}"))
                .or_default()
                .before = Some(profile.into());
        }
        for (name, profile) in &after.profiles {
            self.profiles
                .entry(format!("profiles.{name}"))
                .or_default()
                .after = Some(profile.into());
        }
    }
}

#[derive(Default, Serialize)]
struct ProfileChange {
    before: Option<ProfileLine>,
    after: Option<ProfileLine>,
}

#[derive(Serialize)]
struct ProfileLine {
    model: Option<String>,
    effort: Option<String>,
    config: Option<String>,
}

impl ProfileLine {
    fn render(line: Option<&Self>) -> String {
        line.map_or_else(
            || "(absent)".into(),
            |line| {
                format!(
                    "model={:?}, effort={:?}, config={:?}",
                    line.model, line.effort, line.config
                )
            },
        )
    }
}

impl From<&Profile> for ProfileLine {
    fn from(profile: &Profile) -> Self {
        Self {
            model: profile.model.clone(),
            effort: profile.effort.clone(),
            config: profile.config.clone(),
        }
    }
}

struct Documents {
    docs: BTreeMap<String, DocumentMut>,
    touched: BTreeSet<String>,
}

impl Documents {
    fn read(files: &[ConfigFile]) -> Result<Self> {
        files
            .iter()
            .map(|file| {
                let doc = file
                    .text
                    .parse()
                    .with_context(|| format!("parse {}", file.name))?;
                Ok((file.name.clone(), doc))
            })
            .collect::<Result<_>>()
            .map(|docs| Self {
                docs,
                touched: BTreeSet::new(),
            })
    }

    fn changes(&self, files: &[ConfigFile]) -> Vec<FileChange> {
        self.touched
            .iter()
            .filter_map(|name| {
                let doc = self.docs.get(name)?;
                let text = doc.to_string();
                (!files
                    .iter()
                    .any(|file| &file.name == name && file.text == text))
                .then(|| FileChange {
                    name: name.clone(),
                    text: Some(text),
                })
            })
            .collect()
    }

    fn snapshot(&self, files: &[ConfigFile]) -> Result<Vec<ConfigFile>> {
        set::apply_changes(files, &self.changes(files))
    }

    fn rename_mode(&mut self, plan: &mut Plan) -> Result<()> {
        for (file, doc) in &mut self.docs {
            let Some(profiles) = optional_table(doc.as_table(), "profiles")? else {
                continue;
            };
            let names: Vec<_> = profiles.iter().map(|(name, _)| name.to_owned()).collect();
            for name in names {
                let profile = table_mut(doc.as_table_mut(), &["profiles", &name])?;
                if let Some((key, old)) = profile.get_key_value("acp_mode") {
                    ensure!(
                        !profile.contains_key("mode"),
                        "{file}: profiles.{name} sets both mode and acp_mode"
                    );
                    let mut mode = Key::new("mode");
                    *mode.leaf_decor_mut() = key.leaf_decor().clone();
                    *mode.dotted_decor_mut() = key.dotted_decor().clone();
                    let old = old.clone();
                    profile.remove("acp_mode");
                    profile.entry_format(&mode).or_insert(old);
                    self.touched.insert(file.clone());
                    plan.notes
                        .push(format!("{file}: profiles.{name}.acp_mode becomes mode"));
                }
            }
        }
        Ok(())
    }

    fn find(&self, path: &[&str]) -> Option<(&str, &Item)> {
        self.docs.iter().find_map(|(file, doc)| {
            let (key, parent) = path.split_last()?;
            let table = parent
                .iter()
                .try_fold(doc.as_table() as &dyn TableLike, |table, key| {
                    table.get(key)?.as_table_like()
                })?;
            Some((file.as_str(), table.get(key)?))
        })
    }

    fn table(&mut self, file: &str, path: &[&str]) -> Result<&mut dyn TableLike> {
        self.touched.insert(file.into());
        let doc = self.docs.entry(file.into()).or_default();
        table_mut(doc.as_table_mut(), path)
    }

    fn put(&mut self, path: &[&str], new: Item, overwrite: bool) -> Result<()> {
        let (key, parent) = path.split_last().context("missing configuration key")?;
        let file = if let Some((file, old)) = self.find(path) {
            if same_value(old, &new) {
                return Ok(());
            }
            ensure!(
                overwrite,
                "{} differs from the value being migrated",
                path.join(".")
            );
            file
        } else {
            self.find(parent).map_or(MAIN, |(file, _)| file)
        }
        .to_owned();
        let table = self.table(&file, parent)?;
        let mut new = new;
        if let (Some(old), Some(new)) =
            (table.get(key).and_then(Item::as_value), new.as_value_mut())
        {
            *new.decor_mut() = old.decor().clone();
        }
        table.insert(key, new);
        Ok(())
    }
}

fn same_value(a: &Item, b: &Item) -> bool {
    match (a.as_str(), b.as_str(), a.as_array(), b.as_array()) {
        (Some(a), Some(b), _, _) => a == b,
        (_, _, Some(a), Some(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b.iter())
                    .all(|(a, b)| a.as_str().is_some_and(|a| b.as_str() == Some(a)))
        }
        _ => false,
    }
}

fn optional_table<'a>(parent: &'a dyn TableLike, key: &str) -> Result<Option<&'a dyn TableLike>> {
    parent
        .get(key)
        .map(|item| {
            item.as_table_like()
                .with_context(|| format!("{key} must be a table"))
        })
        .transpose()
}

fn table_mut<'a>(mut table: &'a mut dyn TableLike, path: &[&str]) -> Result<&'a mut dyn TableLike> {
    for key in path {
        let item = table.entry(key).or_insert_with(|| {
            let mut table = Table::new();
            table.set_implicit(true);
            Item::Table(table)
        });
        table = item
            .as_table_like_mut()
            .with_context(|| format!("{} must be a table", path.join(".")))?;
    }
    Ok(table)
}

fn copy(source: &dyn TableLike, from: &str, target: &mut dyn TableLike, to: &str) {
    if let Some((key, item)) = source.get_key_value(from) {
        let mut renamed = Key::new(to);
        *renamed.leaf_decor_mut() = key.leaf_decor().clone();
        *renamed.dotted_decor_mut() = key.dotted_decor().clone();
        target
            .entry_format(&renamed)
            .or_insert_with(|| item.clone());
    }
}

fn string<'a>(table: &'a dyn TableLike, key: &str) -> Result<Option<&'a str>> {
    table
        .get(key)
        .map(|item| {
            item.as_str()
                .with_context(|| format!("{key} must be a string"))
        })
        .transpose()
}

fn migrate_pi(
    docs: &mut Documents,
    legacy: &DocumentMut,
    before: &Config,
    expert_provider: Option<&str>,
    plan: &mut Plan,
) -> Result<()> {
    let raw = legacy.as_table();
    for name in before.profiles.keys() {
        if docs.find(&["profiles", name]).is_some()
            && before
                .resolved(name)
                .is_some_and(|profile| profile.kind == HarnessKind::Pi)
        {
            docs.put(&["profiles", name, "config"], value("main"), true)?;
        }
    }
    let build = optional_table(raw, "build")?;
    let mut delegation = Table::new();
    let mut children = Vec::new();
    if let Some(build) = build {
        if let Some(old) = optional_table(build, "delegation")? {
            copy(old, "mode", &mut delegation, "mode");
            copy(old, "routes", &mut delegation, "routes");
        }
        if let Some(profiles) = optional_table(build, "profiles")? {
            for (name, item) in profiles.iter() {
                let child = item
                    .as_table_like()
                    .with_context(|| format!("build.profiles.{name} must be a table"))?;
                let target = if name == "default" {
                    "build-default"
                } else {
                    name
                };
                ensure!(
                    !children.iter().any(|name| name == target),
                    "build.profiles.default and build.profiles.build-default both migrate to profiles.build-default"
                );
                migrate_child(docs, before, name, target, child, plan)?;
                children.push(target.to_owned());
                if name == "default" {
                    delegation.insert("default_child", value(target));
                    rename_default_routes(&mut delegation)?;
                } else if name == "review" {
                    delegation.insert("review_child", value(target));
                }
            }
        }
        if let Some(projects) = optional_table(build, "review_neutral_docs")? {
            for (project, docs_item) in projects.iter() {
                docs.put(
                    &["projects", project, "review_neutral_docs"],
                    docs_item.clone(),
                    false,
                )?;
            }
        }
    }
    if docs.find(&["profiles", "pi"]).is_none() {
        docs.put(&["profiles", "pi", "harness"], value("pi"), false)?;
        docs.put(&["profiles", "pi", "config"], value("main"), false)?;
    }
    let explore = optional_table(raw, "explore")?;
    if let Some(model) = explore
        .map(|table| string(table, "model"))
        .transpose()?
        .flatten()
    {
        ensure!(
            model
                .split_once('/')
                .is_some_and(|(provider, id)| !provider.is_empty() && !id.is_empty()),
            "[explore].model {model:?} needs a provider; write it as <provider>/<model> in pi.toml and rerun"
        );
        add_research(
            docs,
            &mut delegation,
            &mut children,
            "explore",
            model,
            "Bounded read-only code or documentation research",
        )?;
        plan.notes.push("The migrated explore route uses its profile's model without falling back to the parent's provider.".into());
    }
    if let Some(expert) = optional_table(raw, "expert")? {
        if let Some(model) = string(expert, "model")? {
            let qualified;
            let model = if let Some((provider, model_id)) = model.split_once('/') {
                ensure!(
                    !provider.is_empty() && !model_id.is_empty(),
                    "expert.model must name a provider and model"
                );
                model
            } else {
                let provider = expert_provider
                    .filter(|provider| !provider.trim().is_empty() && !provider.contains('/'))
                    .context(
                        "expert.model has no provider; pass --expert-provider <id> to migrate it",
                    )?;
                qualified = format!("{provider}/{model}");
                &qualified
            };
            add_research(
                docs,
                &mut delegation,
                &mut children,
                "expert",
                model,
                "A hard question that needs a stronger model's read-only opinion",
            )?;
        }
        for (key, item) in expert.iter().filter(|(key, _)| *key != "model") {
            plan.notes.push(format!(
                "Dropped expert.{key} = {}",
                item.to_string().trim()
            ));
        }
    }
    // An explicit delegation table keeps default exploration available without named children.
    delegation.insert("children", strings(children.iter().map(String::as_str)));
    delegation
        .entry("mode")
        .or_insert_with(|| value("standard"));
    if !children.is_empty() {
        plan.notes.push("Profiles using main gain named children in chat and delegation routes in every role that delegates.".into());
    }
    migrate_startup(docs, raw, before)?;
    migrate_config(docs, raw, build, explore, delegation)
}

fn migrate_child(
    docs: &mut Documents,
    before: &Config,
    name: &str,
    target: &str,
    child: &dyn TableLike,
    plan: &mut Plan,
) -> Result<()> {
    let model = string(child, "model")?
        .with_context(|| format!("build.profiles.{name}.model is required"))?;
    let effort = string(child, "effort")?.unwrap_or("off");
    for existing_name in std::iter::once(name).chain((target != name).then_some(target)) {
        if docs.find(&["profiles", existing_name]).is_some() {
            let old = before
                .resolved(existing_name)
                .with_context(|| format!("profiles.{existing_name} uses an unknown harness"))?;
            ensure!(
                old.kind == HarnessKind::Pi
                    && old.profile.model.as_deref() == Some(model)
                    && old.profile.effort.as_deref() == Some(effort),
                "profile conflict: profiles.{existing_name} (harness={:?}, model={:?}, effort={:?}) differs from build.profiles.{name} (harness=\"pi\", model={model:?}, effort={effort:?})",
                old.harness_name,
                old.profile.model,
                old.profile.effort
            );
        }
    }
    if docs.find(&["profiles", target]).is_none() {
        let table = docs.table(MAIN, &["profiles", target])?;
        table.insert("harness", value("pi"));
        copy(child, "model", table, "model");
        copy(child, "effort", table, "effort");
        if !table.contains_key("effort") {
            table.insert("effort", value(effort));
        }
        table.insert("config", value("main"));
        copy(child, "description", table, "description");
        copy(child, "service_tier", table, "service_tier");
    } else {
        for field in ["description", "service_tier"] {
            if let Some(item) = child.get(field) {
                docs.put(&["profiles", target, field], item.clone(), false)?;
            }
        }
    }
    if let Some(role) = string(child, "role")? {
        plan.notes
            .push(format!("Dropped build.profiles.{name}.role: {role}"));
    }
    plan.profiles.insert(
        format!("build.profiles.{name} -> profiles.{target}"),
        ProfileChange {
            before: Some(ProfileLine {
                model: Some(model.into()),
                effort: Some(effort.into()),
                config: None,
            }),
            after: Some(ProfileLine {
                model: Some(model.into()),
                effort: Some(effort.into()),
                config: Some("main".into()),
            }),
        },
    );
    Ok(())
}

fn strings<'a>(values: impl IntoIterator<Item = &'a str>) -> Item {
    value(values.into_iter().collect::<Array>())
}

fn rename_default_routes(delegation: &mut Table) -> Result<()> {
    fn rename(route: &mut dyn TableLike) {
        if let Some(item) = route
            .get_mut("profile")
            .filter(|item| item.as_str() == Some("default"))
        {
            let mut updated = Value::from("build-default");
            if let Some(old) = item.as_value() {
                *updated.decor_mut() = old.decor().clone();
            }
            *item = Item::Value(updated);
        }
    }
    if let Some(routes) = delegation.get_mut("routes") {
        if let Some(array) = routes.as_array_of_tables_mut() {
            for route in array.iter_mut() {
                rename(route);
            }
        } else if let Some(array) = routes.as_array_mut() {
            for route in array.iter_mut() {
                rename(
                    route
                        .as_inline_table_mut()
                        .context("delegation route must be a table")?,
                );
            }
        } else {
            bail!("build.delegation.routes must be an array of tables");
        }
    }
    Ok(())
}

fn add_research(
    docs: &mut Documents,
    delegation: &mut Table,
    children: &mut Vec<String>,
    kind: &str,
    model: &str,
    matches: &str,
) -> Result<()> {
    let name = format!("{kind}-{}", slug(model));
    add_generated(docs, &name, Some(model), Some("off"))?;
    children.push(name.clone());
    let mut route = Table::new();
    route.insert("match", value(matches));
    route.insert("kind", value("explore"));
    route.insert("profile", value(name));
    route.insert("strategy", value("when_delegating"));
    let routes = delegation
        .entry("routes")
        .or_insert_with(|| Item::ArrayOfTables(ArrayOfTables::new()));
    if let Some(array) = routes.as_array_of_tables_mut() {
        array.push(route);
    } else if let Some(array) = routes.as_array_mut() {
        array.push(route.into_inline_table());
    } else {
        bail!("build.delegation.routes must be an array of tables");
    }
    Ok(())
}

fn migrate_startup(docs: &mut Documents, raw: &dyn TableLike, before: &Config) -> Result<()> {
    // Before migration every default launch read pi.toml. Without a saved startup model,
    // keep that with a model-free Pi profile that now carries `main`.
    let legacy_model = optional_table(raw, "startup")?
        .map(|startup| string(startup, "model"))
        .transpose()?
        .flatten();
    if legacy_model.is_none() && before.startup.profile.is_none() {
        let name = model_free_main(docs, before)?;
        docs.put(
            &["startup", "profile"],
            Item::Value(Value::from(name)),
            false,
        )?;
    }
    let Some(startup) = optional_table(raw, "startup")? else {
        return Ok(());
    };
    let mut selected = Table::new();
    for (old, new) in [("model", "profile"), ("build_model", "build_profile")] {
        let Some(model) = string(startup, old)? else {
            continue;
        };
        let name = if old == "build_model" && model.is_empty() {
            // A cleared Build model chose no model, not no settings: Build still read pi.toml.
            model_free_main(docs, before)?
        } else if let Some(name) = before
            .profiles
            .keys()
            .find(|name| plain_pi(before, name, Some(model)))
        {
            name.clone()
        } else {
            ensure!(
                !model.trim().is_empty(),
                "startup.{old} cannot contain a blank model"
            );
            let name = format!("startup-{}", slug(model));
            ensure!(
                !before.profiles.contains_key(&name),
                "profiles.{name} already exists and differs from the generated Pi startup profile (model={model:?})"
            );
            add_generated(docs, &name, Some(model), None)?;
            name
        };
        copy(startup, old, &mut selected, new);
        let item = selected.get_mut(new).context("missing startup selection")?;
        let mut new_value = Value::from(name);
        if let Some(old) = item.as_value() {
            *new_value.decor_mut() = old.decor().clone();
        }
        *item = Item::Value(new_value);
    }
    copy(startup, "ask_profile", &mut selected, "ask_profile");
    for (key, item) in selected.iter() {
        docs.put(&["startup", key], item.clone(), false)?;
    }
    Ok(())
}

/// Whether a profile launches exactly as plain Pi with `model` would: the `pi` harness and
/// nothing else that changes the route, login or billing.
fn plain_pi(before: &Config, name: &str, model: Option<&str>) -> bool {
    before.resolved(name).is_some_and(|resolved| {
        let profile = resolved.profile;
        resolved.harness_name == "pi"
            && resolved.kind == HarnessKind::Pi
            && profile.model.as_deref() == model
            && profile.effort.is_none()
            && profile.args.is_empty()
            && profile.fallback.is_none()
            && profile.service_tier.is_none()
            && profile.acp_mode.is_none()
            // An unconfigured legacy Pi profile gains main during migration.
            && matches!(profile.config.as_deref(), None | Some("main"))
    })
}

/// The model-free Pi profile carrying `main`: `pi` when it is still plain, else `pi-main`.
fn model_free_main(docs: &mut Documents, before: &Config) -> Result<String> {
    if plain_pi(before, "pi", None) {
        return Ok("pi".into());
    }
    add_generated(docs, "pi-main", None, None)?;
    Ok("pi-main".into())
}

fn add_generated(
    docs: &mut Documents,
    name: &str,
    model: Option<&str>,
    effort: Option<&str>,
) -> Result<()> {
    if docs.find(&["profiles", name]).is_some() {
        let get = |key| {
            docs.find(&["profiles", name, key])
                .and_then(|(_, item)| item.as_str())
        };
        ensure!(
            get("harness") == Some("pi")
                && get("model") == model
                && get("effort") == effort
                && get("config") == Some("main")
                && get("mode").is_none(),
            "profiles.{name} already exists and differs from the generated Pi profile (model={model:?}, effort={effort:?})"
        );
        return Ok(());
    }
    let table = docs.table(MAIN, &["profiles", name])?;
    table.insert("harness", value("pi"));
    if let Some(model) = model {
        table.insert("model", value(model));
    }
    if let Some(effort) = effort {
        table.insert("effort", value(effort));
    }
    table.insert("config", value("main"));
    Ok(())
}

fn slug(model: &str) -> String {
    let mut slug = String::new();
    for ch in model.chars().flat_map(char::to_lowercase) {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            slug.push(ch);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug
}

fn migrate_config(
    docs: &mut Documents,
    raw: &dyn TableLike,
    build: Option<&dyn TableLike>,
    explore: Option<&dyn TableLike>,
    delegation: Table,
) -> Result<()> {
    let mcp = optional_table(raw, "mcp")?;
    let servers = mcp
        .map(|table| optional_table(table, "servers"))
        .transpose()?
        .flatten();
    ensure!(
        docs.find(&["configs", "main"]).is_none(),
        "configs.main already exists; move it before migrating pi.toml"
    );
    let main = docs.table(CONFIGS, &["configs", "main"])?;
    main.insert(
        "mcp",
        strings(
            servers
                .into_iter()
                .flat_map(|servers| servers.iter().map(|(name, _)| name)),
        ),
    );
    for key in SETTINGS {
        copy(raw, key, main, key);
    }
    for (key, source, fields) in [
        ("build", build, &["max_parallel"][..]),
        ("explore", explore, &["max_turns", "timeout_secs"][..]),
    ] {
        if let Some(source) = source {
            let mut table = Table::new();
            for field in fields {
                copy(source, field, &mut table, field);
            }
            if !table.is_empty() {
                main.insert(key, Item::Table(table));
            }
        }
    }
    main.insert("delegation", Item::Table(delegation));
    if let (Some(mcp), Some(servers)) = (mcp, servers) {
        for (name, _) in servers.iter() {
            ensure!(
                docs.find(&["mcp", "servers", name]).is_none(),
                "mcp.servers.{name} already exists; resolve the duplicate before migrating"
            );
        }
        if docs
            .docs
            .get(MCP)
            .and_then(|doc| doc.get("mcp"))
            .and_then(Item::as_table_like)
            .is_some_and(|mcp| mcp.contains_key("servers"))
        {
            let target = docs.table(MCP, &["mcp", "servers"])?;
            for (name, _) in servers.iter() {
                copy(servers, name, target, name);
            }
        } else {
            copy(mcp, "servers", docs.table(MCP, &["mcp"])?, "servers");
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "migrate_profiles_tests.rs"]
mod tests;
