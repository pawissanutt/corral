//! One configuration document, possibly spread across several files.
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    io::Read,
    path::Path,
};

use anyhow::{Context, Result, bail, ensure};
use corral_types::ConfigProblem;
#[cfg(unix)]
use corral_types::Refusal;
use sha2::{Digest, Sha256};
use toml::{Table, Value};

use super::{Config, parse_problem, problem, removed};

const MAIN: &str = "corral.toml";
const MAX_FILES: usize = 64;
const MAX_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigFile {
    pub name: String,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct FileChange {
    pub name: String,
    pub text: Option<String>,
}

pub fn read(state_dir: &Path) -> Result<Vec<ConfigFile>> {
    disk::read(state_dir, MAIN)
}

/// Parse and merge a snapshot without checking policy or looking at the filesystem.
pub fn parse(files: &[ConfigFile]) -> Result<Config, ConfigProblem> {
    if let [file] = files {
        validate_files(files)?;
        return Config::parse(&file.text).map_err(|mut problem| {
            problem.file = Some(file.name.clone());
            problem
        });
    }
    let merged = Merged::parse(files).map_err(|problems| {
        problems
            .into_iter()
            .next()
            .unwrap_or_else(|| set_problem(None, "could not merge configuration files".into()))
    })?;
    merged.config()
}

/// Hash the files in set order: corral.toml first, then fragments in name order.
pub fn revision(files: &[ConfigFile]) -> String {
    if let [file] = files
        && file.name == MAIN
    {
        return format!("{:x}", Sha256::digest(file.text.as_bytes()));
    }
    let mut digest = Sha256::new();
    for file in files {
        digest.update(file.name.as_bytes());
        digest.update(b"\0");
        digest.update(file.text.len().to_string().as_bytes());
        digest.update(b"\0");
        digest.update(file.text.as_bytes());
    }
    format!("{:x}", digest.finalize())
}

pub fn write(state_dir: &Path, expected_revision: &str, changes: &[FileChange]) -> Result<String> {
    disk::write(state_dir, expected_revision, changes, None)
}

/// Read the private legacy Pi document without following symlinks.
#[cfg(unix)]
pub fn read_legacy_pi(state_dir: &Path) -> Result<Option<String>> {
    disk::read_legacy_pi(state_dir)
}

/// Check a configuration candidate for a migration that will archive pi.toml.
#[cfg(unix)]
pub fn check_migration(root: &Path, files: &[ConfigFile]) -> Result<Config, Vec<ConfigProblem>> {
    Config::check_candidate(root, &root.join(".corral-next"), files, true)
}

/// Save through the regular config writer, then archive the exact legacy document read.
#[cfg(unix)]
pub fn write_migration(
    state_dir: &Path,
    expected_revision: &str,
    changes: &[FileChange],
    legacy_text: &str,
) -> Result<String> {
    disk::write(state_dir, expected_revision, changes, Some(legacy_text))
}

#[derive(Debug)]
pub struct StaleRevision;

impl fmt::Display for StaleRevision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Saved configuration changed. Reload it before saving.")
    }
}

impl std::error::Error for StaleRevision {}

/// Apply a save's changes to an in-memory set, without checking the schema or writing.
pub fn apply_changes(files: &[ConfigFile], changes: &[FileChange]) -> Result<Vec<ConfigFile>> {
    let mut next: BTreeMap<&str, &str> = files
        .iter()
        .map(|file| (file.name.as_str(), file.text.as_str()))
        .collect();
    let mut seen = BTreeSet::new();
    for change in changes {
        let name = change.name.as_str();
        ensure!(valid_name(name), "invalid configuration file name {name:?}");
        ensure!(seen.insert(name), "repeated change to {name:?}");
        if let Some(text) = &change.text {
            ensure!(text.len() <= MAX_BYTES, "{name} is too large");
            next.insert(name, text);
        } else {
            next.remove(name);
        }
    }
    ensure!(
        next.len() <= MAX_FILES,
        "at most {MAX_FILES} configuration files are allowed"
    );
    let main = next.remove(MAIN).map(|text| (MAIN, text));
    Ok(main
        .into_iter()
        .chain(next)
        .map(|(name, text)| ConfigFile {
            name: name.into(),
            text: text.into(),
        })
        .collect())
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let primary = path
            .file_name()
            .context("missing configuration file name")?;
        let state_dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let files = disk::read(state_dir, Path::new(primary))
            .with_context(|| format!("reading configuration {}", path.display()))?;
        let first = files
            .first()
            .filter(|file| file.name == MAIN)
            .with_context(|| format!("missing configuration {}", path.display()))?;
        let merged = Merged::parse(&files).map_err(|problems| load_error(path, &problems))?;
        let removed = merged.removed_problems(state_dir, false);
        if !removed.is_empty() {
            return Err(load_error(path, &removed));
        }
        if files.len() == 1 {
            let config = Self::parse(&first.text)
                .with_context(|| format!("parsing configuration {}", path.display()))?;
            let problems = config.validate_on_load();
            return finish_load(path, config, problems);
        }
        let config = merged.config()?;
        let mut problems = config.validate_on_load();
        merged.annotate(&mut problems);
        finish_load(path, config, problems)
    }

    pub fn check_files(root: &Path, files: &[ConfigFile]) -> Result<Self, Vec<ConfigProblem>> {
        Self::check_candidate(root, &root.join(".corral-next"), files, false)
    }

    fn check_candidate(
        root: &Path,
        state_dir: &Path,
        files: &[ConfigFile],
        archive_pi: bool,
    ) -> Result<Self, Vec<ConfigProblem>> {
        let merged = Merged::parse(files)?;
        let removed = merged.removed_problems(state_dir, archive_pi);
        if !removed.is_empty() {
            return Err(removed);
        }
        if let [file] = files {
            return Self::check(root, &file.text).map_err(|mut problems| {
                for problem in &mut problems {
                    problem.file = Some(file.name.clone());
                }
                problems
            });
        }
        let config = merged.config().map_err(|problem| vec![problem])?;
        let mut problems = config.validate(root);
        if problems.is_empty() {
            Ok(config)
        } else {
            merged.annotate(&mut problems);
            Err(problems)
        }
    }
}

fn finish_load(path: &Path, config: Config, problems: Vec<ConfigProblem>) -> Result<Config> {
    if problems.is_empty() {
        Ok(config)
    } else {
        Err(load_error(path, &problems))
    }
}

fn load_error(path: &Path, problems: &[ConfigProblem]) -> anyhow::Error {
    anyhow::anyhow!(format_problems(
        &format!("invalid configuration {}:", path.display()),
        problems
    ))
}

pub fn format_problems(heading: &str, problems: &[ConfigProblem]) -> String {
    let mut message = heading.to_owned();
    for problem in problems {
        message.push_str(&format!("\n  {problem}"));
    }
    message
}

#[cfg(unix)]
fn config_refusal(problems: Vec<ConfigProblem>) -> Refusal {
    Refusal {
        reason: format_problems("configuration problems:", &problems),
        next: Vec::new(),
        problems: Some(problems),
    }
}

/// The authored value (not a built-in default or inherited field) and its source.
/// A table shared across files is attributed to its first contributing file.
pub struct LocatedValue<'a> {
    pub file: &'a str,
    pub value: serde_json::Value,
}

pub fn lookup<'a>(
    files: &'a [ConfigFile],
    key: &str,
) -> Result<Option<LocatedValue<'a>>, Vec<ConfigProblem>> {
    let merged = Merged::parse(files)?;
    Ok(merged.lookup(key))
}

struct Merged<'a> {
    value: Value,
    sources: Sources<'a>,
    first: Option<&'a str>,
}

type Sources<'a> = BTreeMap<String, Source<'a>>;

struct Source<'a> {
    file: &'a str,
    children: Sources<'a>,
}

impl<'a> Merged<'a> {
    fn parse(files: &'a [ConfigFile]) -> Result<Self, Vec<ConfigProblem>> {
        validate_files(files).map_err(|problem| vec![problem])?;
        let mut table = Table::new();
        let mut sources = BTreeMap::new();
        let mut problems = Vec::new();
        for file in files {
            match toml::from_str::<Table>(&file.text) {
                Ok(fragment) => merge(
                    &mut table,
                    fragment,
                    &mut Vec::new(),
                    &file.name,
                    &mut sources,
                    &mut problems,
                ),
                Err(error) => {
                    let mut problem = parse_problem(&file.text, &error, None);
                    problem.file = Some(file.name.clone());
                    problems.push(problem);
                }
            }
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        Ok(Self {
            value: Value::Table(table),
            sources,
            first: files.first().map(|file| file.name.as_str()),
        })
    }

    fn removed_problems(&self, state_dir: &Path, archive_pi: bool) -> Vec<ConfigProblem> {
        let mut problems = self
            .value
            .as_table()
            .map_or_else(Vec::new, |table| removed::problems(table, state_dir));
        problems.retain_mut(|problem| {
            if problem.key.as_deref() == Some(removed::PI_FILE) {
                !archive_pi
            } else {
                self.annotate(std::slice::from_mut(problem));
                true
            }
        });
        problems
    }

    fn config(&self) -> Result<Config, ConfigProblem> {
        // Reuse the ordinary deserializer, including its unknown-field key reporting.
        let text = toml::to_string(&self.value)
            .map_err(|error| set_problem(self.first, error.to_string()))?;
        Config::parse(&text).map_err(|mut problem| {
            problem.line = None;
            problem.column = None;
            self.annotate(std::slice::from_mut(&mut problem));
            problem
        })
    }

    fn annotate(&self, problems: &mut [ConfigProblem]) {
        for problem in problems {
            let source = problem
                .key
                .as_deref()
                .and_then(|key| self.diagnostic_source(key));
            problem.file = source.or(self.first).map(str::to_owned);
        }
    }

    fn diagnostic_source(&self, mut key: &str) -> Option<&'a str> {
        let mut sources = &self.sources;
        let mut file = None;
        // Diagnostics use a display path, not TOML-quoted keys. Try the longest
        // matching component first, then continue within that table if present.
        loop {
            let boundaries = key.rmatch_indices(['.', '[']).map(|(index, _)| index);
            let Some((source, tail)) =
                std::iter::once(key.len())
                    .chain(boundaries)
                    .find_map(|index| {
                        sources
                            .get(&key[..index])
                            .map(|source| (source, &key[index..]))
                    })
            else {
                break;
            };
            file = Some(source.file);
            let Some(tail) = tail.strip_prefix('.') else {
                // An array's indexed children all share the array's owner.
                break;
            };
            key = tail;
            sources = &source.children;
        }
        file
    }

    fn lookup(&self, key: &str) -> Option<LocatedValue<'a>> {
        let mut value = &self.value;
        let mut sources = &self.sources;
        let mut file = None;
        for part in dotted_path(key)? {
            value = match value {
                Value::Table(table) => {
                    if let Some(source) = sources.get(&part) {
                        file = Some(source.file);
                        sources = &source.children;
                    }
                    table.get(&part)?
                }
                Value::Array(items) => items.get(part.parse::<usize>().ok()?)?,
                _ => return None,
            };
        }
        Some(LocatedValue {
            file: file?,
            value: json_value(value),
        })
    }
}

fn dotted_path(key: &str) -> Option<Vec<String>> {
    // Let TOML handle quoted segments, such as profiles."foo.bar".model.
    let mut table: Table = toml::from_str(&format!("{key} = true")).ok()?;
    let mut parts = Vec::new();
    while table.len() == 1 {
        let (key, value) = table.into_iter().next()?;
        parts.push(key);
        match value {
            Value::Table(next) => table = next,
            Value::Boolean(true) => return Some(parts),
            _ => return None,
        }
    }
    None
}

fn merge<'a>(
    to: &mut Table,
    from: Table,
    path: &mut Vec<String>,
    file: &'a str,
    sources: &mut Sources<'a>,
    problems: &mut Vec<ConfigProblem>,
) {
    for (key, value) in from {
        path.push(key.clone());
        if let Some(previous) = sources.get_mut(&key) {
            if let (Some(Value::Table(into)), Value::Table(from)) = (to.get_mut(&key), value) {
                merge(into, from, path, file, &mut previous.children, problems);
            } else {
                let mut conflict = problem(
                    path.join("."),
                    format!("set in both {} and {file}", previous.file),
                );
                conflict.file = Some(file.to_owned());
                problems.push(conflict);
            }
        } else {
            let mut children = BTreeMap::new();
            let value = match value {
                Value::Table(from) => {
                    let mut table = Table::new();
                    merge(&mut table, from, path, file, &mut children, problems);
                    Value::Table(table)
                }
                value => value,
            };
            sources.insert(key.clone(), Source { file, children });
            to.insert(key, value);
        }
        path.pop();
    }
}

fn json_value(value: &Value) -> serde_json::Value {
    match value {
        Value::String(value) => value.clone().into(),
        Value::Integer(value) => (*value).into(),
        Value::Float(value) => (*value).into(),
        Value::Boolean(value) => (*value).into(),
        Value::Datetime(value) => value.to_string().into(),
        Value::Array(items) => serde_json::Value::Array(items.iter().map(json_value).collect()),
        Value::Table(table) => serde_json::Value::Object(
            table
                .iter()
                .map(|(key, value)| (key.clone(), json_value(value)))
                .collect(),
        ),
    }
}

fn is_fragment(name: &[u8]) -> bool {
    !name.starts_with(b".")
        && name.ends_with(b".toml")
        && !name.contains(&b'/')
        && !name.contains(&0)
}

fn fragment_name(name: &str) -> Option<&str> {
    let name = name.strip_prefix("config/")?;
    is_fragment(name.as_bytes()).then_some(name)
}

fn valid_name(name: &str) -> bool {
    name == MAIN || fragment_name(name).is_some()
}

fn validate_files(files: &[ConfigFile]) -> Result<(), ConfigProblem> {
    if files.len() > MAX_FILES {
        return Err(set_problem(
            None,
            format!("at most {MAX_FILES} configuration files are allowed"),
        ));
    }
    let mut seen = BTreeSet::new();
    for file in files {
        let reason = if !valid_name(&file.name) {
            "invalid configuration file name"
        } else if !seen.insert(&file.name) {
            "repeated configuration file name"
        } else if file.text.len() > MAX_BYTES {
            "configuration file is too large"
        } else {
            continue;
        };
        return Err(set_problem(Some(&file.name), reason.into()));
    }
    Ok(())
}

fn set_problem(file: Option<&str>, message: String) -> ConfigProblem {
    ConfigProblem {
        file: file.map(str::to_owned),
        key: None,
        message,
        line: None,
        column: None,
    }
}

fn read_text(file: std::fs::File, name: &str) -> Result<String> {
    let mut text = String::new();
    file.take(MAX_BYTES as u64 + 1)
        .read_to_string(&mut text)
        .with_context(|| format!("read {name} as UTF-8"))?;
    ensure!(text.len() <= MAX_BYTES, "{name} is too large");
    Ok(text)
}

#[cfg(unix)]
mod disk {
    use std::{
        fs::{File, Metadata, TryLockError},
        io::Write,
        os::unix::fs::MetadataExt,
    };

    use rustix::{
        fs::{
            AtFlags, Dir, FileType, Mode, OFlags, mkdirat, open, openat, renameat, statat, unlinkat,
        },
        io::Errno,
    };

    use super::*;

    const DIR: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::CLOEXEC)
        .union(OFlags::NOFOLLOW);
    const PRIVATE_DIR: Mode = Mode::RUSR.union(Mode::WUSR).union(Mode::XUSR);

    pub(super) fn read(state_dir: &Path, main: impl AsRef<Path>) -> Result<Vec<ConfigFile>> {
        let state = open_state(state_dir)?;
        Ok(Snapshot::read(&state, main.as_ref())?.files)
    }

    fn open_state(state_dir: &Path) -> Result<File> {
        open(state_dir, DIR, Mode::empty())
            .map(File::from)
            .with_context(|| format!("open configuration directory {}", state_dir.display()))
    }

    fn open_fragments(state: &File) -> Result<Option<File>> {
        match openat(state, "config", DIR, Mode::empty()) {
            Ok(fd) => Ok(Some(File::from(fd))),
            Err(Errno::NOENT) => Ok(None),
            Err(error) => Err(error).context("open config/ as a real directory"),
        }
    }

    struct Snapshot {
        files: Vec<ConfigFile>,
        metadata: Vec<Metadata>,
        fragments: Option<File>,
    }

    impl Snapshot {
        fn read(state: &File, main: &Path) -> Result<Self> {
            let mut snapshot = Self {
                files: Vec::new(),
                metadata: Vec::new(),
                fragments: open_fragments(state)?,
            };
            if let Some((text, metadata)) = read_file(state, main, MAIN)? {
                snapshot.files.push(ConfigFile {
                    name: MAIN.into(),
                    text,
                });
                snapshot.metadata.push(metadata);
            }
            if let Some(dir) = &snapshot.fragments {
                let mut names = Vec::new();
                for entry in Dir::read_from(dir).context("list config/")? {
                    let entry = entry.context("read config/ directory entry")?;
                    let name = entry.file_name();
                    if !is_fragment(name.to_bytes()) {
                        continue;
                    }
                    let stat = match statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
                        Ok(stat) => stat,
                        Err(Errno::NOENT) => continue,
                        Err(error) => return Err(error).context("inspect config/ directory entry"),
                    };
                    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
                        continue;
                    }
                    ensure!(
                        snapshot.files.len() + names.len() < MAX_FILES,
                        "at most {MAX_FILES} configuration files are allowed"
                    );
                    names.push(
                        name.to_str()
                            .context("config/ file name must be UTF-8")?
                            .to_owned(),
                    );
                }
                names.sort_unstable();
                for name in names {
                    let label = format!("config/{name}");
                    if let Some((text, metadata)) = read_file(dir, Path::new(&name), &label)? {
                        snapshot.files.push(ConfigFile { name: label, text });
                        snapshot.metadata.push(metadata);
                    }
                }
            }
            Ok(snapshot)
        }

        fn still_current(&self, other: &Self) -> Result<bool> {
            let directory_identity = |snapshot: &Self| {
                snapshot
                    .fragments
                    .as_ref()
                    .map(|dir| {
                        let metadata = dir.metadata().context("inspect open config/ directory")?;
                        Ok::<_, anyhow::Error>((metadata.dev(), metadata.ino()))
                    })
                    .transpose()
            };
            let identity = |meta: &Metadata| (meta.dev(), meta.ino(), meta.mode());
            Ok(self.files == other.files
                && self
                    .metadata
                    .iter()
                    .map(identity)
                    .eq(other.metadata.iter().map(identity))
                && directory_identity(self)? == directory_identity(other)?)
        }
    }

    fn read_file(dir: &File, path: &Path, name: &str) -> Result<Option<(String, Metadata)>> {
        let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOFOLLOW;
        let file = match openat(dir, path, flags, Mode::empty()) {
            Ok(fd) => File::from(fd),
            Err(Errno::NOENT) => return Ok(None),
            Err(error) => return Err(error).with_context(|| format!("open {name}")),
        };
        let metadata = file.metadata().with_context(|| format!("inspect {name}"))?;
        ensure!(metadata.is_file(), "{name} is not a regular file");
        ensure!(metadata.len() <= MAX_BYTES as u64, "{name} is too large");
        Ok(Some((read_text(file, name)?, metadata)))
    }

    pub(super) fn read_legacy_pi(state_dir: &Path) -> Result<Option<String>> {
        let (text, metadata) = crate::pi_preferences::read_file(&open_state(state_dir)?)?;
        Ok(metadata.map(|_| text))
    }

    pub(super) fn write(
        state_dir: &Path,
        expected_revision: &str,
        changes: &[FileChange],
        legacy_text: Option<&str>,
    ) -> Result<String> {
        let state = open_state(state_dir)?;
        match state.try_lock() {
            Ok(()) => (),
            Err(TryLockError::WouldBlock) => {
                bail!("configuration is being saved; reload and try again")
            }
            Err(error) => return Err(error).context("lock configuration directory for writing"),
        }
        let _lock = SaveLock(&state);
        let mut current = Snapshot::read(&state, Path::new(MAIN))?;
        if expected_revision != revision(&current.files) {
            return Err(StaleRevision.into());
        }
        let files = apply_changes(&current.files, changes)?;
        let root = state_dir
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        Config::check_candidate(root, state_dir, &files, legacy_text.is_some())
            .map_err(config_refusal)?;
        let archive = legacy_text
            .map(|expected| removed::Archive::prepare(&state, expected))
            .transpose()?;
        if current.files == files && archive.is_none() {
            return Ok(revision(&files));
        }
        if current.fragments.is_none() && files.iter().any(|file| file.name != MAIN) {
            match mkdirat(&state, "config", PRIVATE_DIR) {
                Ok(()) => (),
                Err(Errno::EXIST) => return Err(StaleRevision.into()),
                Err(error) => return Err(error).context("create config/ directory"),
            }
            current.fragments = open_fragments(&state)?;
        }
        let mut writes = Vec::new();
        for change in changes {
            let previous = current
                .files
                .iter()
                .position(|file| file.name == change.name);
            let old_text = previous.map(|i| current.files[i].text.as_str());
            if old_text == change.text.as_deref() {
                continue;
            }
            let (dir, dest) = match fragment_name(&change.name) {
                Some(name) => (
                    current
                        .fragments
                        .as_ref()
                        .context("missing config/ directory")?,
                    name,
                ),
                None => (&state, change.name.as_str()),
            };
            match statat(dir, dest, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat) => ensure!(
                    FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile,
                    "{} is not a regular file",
                    change.name
                ),
                Err(Errno::NOENT) => (),
                Err(error) => {
                    return Err(error).with_context(|| format!("inspect {}", change.name));
                }
            }
            let temp = change
                .text
                .as_ref()
                .map(|text| Candidate::new(dir, text, previous.map(|i| &current.metadata[i])))
                .transpose()?;
            writes.push((dir, dest, temp));
        }
        // External editors need not take our lock; recheck before publishing any file.
        if !current.still_current(&Snapshot::read(&state, Path::new(MAIN))?)? {
            return Err(StaleRevision.into());
        }
        if let Some(archive) = &archive {
            archive.recheck(&state)?;
        }
        for (dir, dest, temp) in writes {
            match temp {
                Some(temp) => renameat(dir, temp.name.as_str(), dir, dest)
                    .with_context(|| format!("replace {dest}"))?,
                None => unlinkat(dir, dest, AtFlags::empty())
                    .with_context(|| format!("delete {dest}"))?,
            }
        }
        if let Some(dir) = &current.fragments {
            dir.sync_all().context("sync config/ directory")?;
        }
        if let Some(archive) = archive {
            archive.finish(&state)?;
        }
        state.sync_all().context("sync configuration directory")?;
        Ok(revision(&files))
    }

    // Explicitly unlock even if a forked child briefly retains the descriptor.
    struct SaveLock<'a>(&'a File);

    impl Drop for SaveLock<'_> {
        fn drop(&mut self) {
            let _ = self.0.unlock();
        }
    }

    struct Candidate<'a> {
        dir: &'a File,
        name: String,
    }

    impl<'a> Candidate<'a> {
        fn new(dir: &'a File, text: &str, previous: Option<&Metadata>) -> Result<Self> {
            let token = getrandom::u64().context("name configuration candidate")?;
            let name = format!(".config-{token:016x}.tmp");
            let flags =
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW;
            let mut file = File::from(
                openat(dir, name.as_str(), flags, Mode::RUSR | Mode::WUSR)
                    .context("create configuration candidate")?,
            );
            let temp = Self { dir, name };
            file.write_all(text.as_bytes())
                .context("write configuration candidate")?;
            if let Some(metadata) = previous {
                file.set_permissions(metadata.permissions())
                    .context("preserve configuration permissions")?;
            }
            file.sync_all().context("sync configuration candidate")?;
            Ok(temp)
        }
    }

    impl Drop for Candidate<'_> {
        fn drop(&mut self) {
            let _ = unlinkat(self.dir, self.name.as_str(), AtFlags::empty());
        }
    }
}

#[cfg(not(unix))]
mod disk {
    use std::{fs, io::ErrorKind};

    use super::*;

    pub(super) fn read(state_dir: &Path, main: impl AsRef<Path>) -> Result<Vec<ConfigFile>> {
        let mut files = Vec::new();
        let main = state_dir.join(main);
        match fs::symlink_metadata(&main) {
            Ok(meta) => {
                ensure!(meta.is_file(), "{MAIN} is not a regular file");
                let file =
                    fs::File::open(&main).with_context(|| format!("open {}", main.display()))?;
                files.push(ConfigFile {
                    name: MAIN.into(),
                    text: read_text(file, MAIN)?,
                });
            }
            Err(error) if error.kind() == ErrorKind::NotFound => (),
            Err(error) => return Err(error).with_context(|| format!("inspect {}", main.display())),
        }
        let config = state_dir.join("config");
        match fs::symlink_metadata(&config) {
            Ok(meta) => ensure!(meta.is_dir(), "config/ is not a real directory"),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(files),
            Err(error) => return Err(error).context("inspect config/ directory"),
        }
        let mut fragments = Vec::new();
        for entry in fs::read_dir(config).context("list config/")? {
            let entry = entry.context("read config/ directory entry")?;
            let name = entry.file_name();
            if !is_fragment(name.as_encoded_bytes())
                || !entry
                    .file_type()
                    .context("inspect config/ directory entry")?
                    .is_file()
            {
                continue;
            }
            ensure!(
                files.len() + fragments.len() < MAX_FILES,
                "at most {MAX_FILES} configuration files are allowed"
            );
            let name = name.to_str().context("config/ file name must be UTF-8")?;
            let name = format!("config/{name}");
            let file = fs::File::open(entry.path()).with_context(|| format!("open {name}"))?;
            fragments.push(ConfigFile {
                text: read_text(file, &name)?,
                name,
            });
        }
        fragments.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        files.extend(fragments);
        Ok(files)
    }

    pub(super) fn write(
        _state_dir: &Path,
        _expected_revision: &str,
        _changes: &[FileChange],
        _legacy_text: Option<&str>,
    ) -> Result<String> {
        bail!("saving a configuration set requires a supported Unix host")
    }
}

#[cfg(test)]
#[path = "set_tests.rs"]
mod tests;
