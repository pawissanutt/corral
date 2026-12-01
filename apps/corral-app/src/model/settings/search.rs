//! The searchable Settings catalogue: editable anchors, named entries and local sections.

use std::cmp::Reverse;
use std::collections::BTreeSet;

use toml_edit::DocumentMut;

use super::document::{self, Path, Seg};
use super::labels::{self, Home};
use super::{automation, configs, form};

const MAX_HITS: usize = 20;

/// A result with its section breadcrumb and the key to open. An empty key opens the section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub section: &'static str,
    pub title: String,
    pub key: Path,
    pub home: Home,
    pub score: u16,
}

/// Matches every query word, regardless of case. Exact labels and keys beat partial matches;
/// ties keep catalogue order. Values help find a field but are not shown in a hit.
pub fn search(view: &DocumentMut, query: &str) -> Vec<Hit> {
    let normalized = query
        .split_whitespace()
        .map(str::to_lowercase)
        .collect::<Vec<_>>();
    if normalized.is_empty() {
        return Vec::new();
    }
    let query = normalized.join(" ");
    let words: Vec<_> = normalized.iter().map(String::as_str).collect();
    let mut hits = Vec::new();
    let mut add = |home: Home, key: Path, title: String, label: &str, note: &str, value: &str| {
        let section = home.section();
        let key_text = key.to_string();
        if let Some(score) = score(
            &query,
            &words,
            [&title, label, &key_text, section, note, value],
        ) {
            hits.push(Hit {
                section,
                title,
                key,
                home,
                score,
            });
        }
    };
    let mut seen = BTreeSet::new();
    for key in anchors(view).filter(|key| seen.insert(key.clone())) {
        let name = entry_name(&key);
        let label = labels::label(&key);
        let (title, label, note) = match (name, label) {
            (Some(name), Some(label)) => (
                format!("{name} › {}", label.title),
                label.title,
                label.note.unwrap_or_default(),
            ),
            (None, Some(label)) => (
                label.title.into(),
                label.title,
                label.note.unwrap_or_default(),
            ),
            (Some(name), None) => (name, "", ""),
            (None, None) => continue,
        };
        let value = if label.is_empty() {
            String::new()
        } else {
            document::get(view, &key)
                .and_then(|item| item.as_value())
                .map(document::shown)
                .unwrap_or_default()
        };
        add(labels::home(&key), key, title, label, note, &value);
    }
    for (home, note) in [
        (Home::Overview, "workspace setup health needs attention"),
        (Home::General, "this device launch landing confirmation"),
        (
            Home::Appearance,
            "theme light dark palette density text size motion markdown",
        ),
        (
            Home::Notifications,
            "push alerts quiet hours needs you landed gate",
        ),
        (Home::Connection, "enrol attach pair relay server"),
        (Home::Devices, "paired devices revoke forget access"),
        (Home::Daemon, "host version listener origins capabilities"),
        (
            Home::File,
            "raw TOML text editor corral.toml configuration files",
        ),
    ] {
        let title = if home == Home::File {
            "File"
        } else {
            home.section()
        };
        add(home, Path::of(&[]), title.into(), title, note, "");
    }
    hits.sort_by_key(|hit| Reverse(hit.score));
    hits.truncate(MAX_HITS);
    hits
}

/// What the search offers: every hit over the draft, or without one (no connection, the file
/// not read yet) only the sections that do not edit the file.
pub fn hits(view: Option<&DocumentMut>, query: &str) -> Vec<Hit> {
    match view {
        Some(view) => search(view, query),
        None => search(&DocumentMut::new(), query)
            .into_iter()
            .filter(|hit| hit.key.0.is_empty() && !hit.home.in_file())
            .collect(),
    }
}

fn anchors(view: &DocumentMut) -> impl Iterator<Item = Path> + '_ {
    let startup =
        ["ask_profile", "build_profile", "profile"].map(|key| Path::of(&["startup", key]));
    let extra_config = document::names(view, configs::ROOT)
        .into_iter()
        .flat_map(|name| {
            [
                &["skills", "enabled"][..],
                &["skills", "user_dirs"],
                &["hosted_tools", "web_search"],
                &["hosted_tools", "image_gen"],
                &["web"],
                &["delegation", "routes"],
            ]
            .map(|keys| configs::path(&name, keys))
        });
    let automation = ["agents", "rules"].into_iter().flat_map(|section| {
        automation::names(view, section)
            .into_iter()
            .map(move |name| Path::of(&["automation", section, &name]))
    });
    form::anchors(view)
        .into_iter()
        .chain(startup)
        .chain(extra_config)
        .chain(automation)
}

fn entry_name(key: &Path) -> Option<String> {
    match key.0.as_slice() {
        [
            Seg::Key(root),
            Seg::Key(name),
            Seg::Key(group),
            Seg::Key(routes),
            Seg::Index(index),
            ..,
        ] if root == "configs" && group == "delegation" && routes == "routes" => {
            Some(format!("{name} › Hint {}", index + 1))
        }
        [Seg::Key(root), Seg::Key(name), ..]
            if matches!(
                root.as_str(),
                "profiles" | "projects" | "configs" | "extensions" | "harnesses"
            ) =>
        {
            Some(name.clone())
        }
        [Seg::Key(root), Seg::Index(index), ..] if root == "routing" => {
            Some(format!("Rule {}", index + 1))
        }
        [Seg::Key(root), Seg::Key(_), Seg::Key(name), ..] if root == "automation" => {
            Some(name.clone())
        }
        _ => None,
    }
}

fn score(query: &str, words: &[&str], fields: [&str; 6]) -> Option<u16> {
    let [title, label, key, section, note, value] = fields.map(str::to_lowercase);
    Some(if title == query || key == query {
        105
    } else if label == query {
        100
    } else if !words.iter().all(|word| {
        [&title, &label, &key, &section, &note, &value]
            .into_iter()
            .any(|text| text.contains(word))
    }) {
        return None;
    } else if title.starts_with(query) || label.starts_with(query) {
        80
    } else if title.contains(query) || label.contains(query) || key.contains(query) {
        60
    } else if words
        .iter()
        .all(|word| title.contains(word) || key.contains(word))
    {
        40
    } else {
        20
    })
}

#[cfg(test)]
#[path = "search_tests.rs"]
mod tests;
