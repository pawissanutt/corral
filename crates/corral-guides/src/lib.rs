//! Operator help compiled into each client; no runtime guide file or daemon lookup.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use serde::Serialize;

/// Identity of the embedded corpus; the digest covers the generated content and text index.
#[derive(Debug, Serialize)]
pub struct Build {
    pub schema: u32,
    pub digest: String,
    pub version: String,
}

/// A guide's introduction or one heading's body including its subordinate headings.
#[derive(Debug, Serialize)]
pub struct Section {
    pub id: String,
    pub guide_title: String,
    pub title: String,
    pub markdown: String,
    pub links: Vec<Link>,
}

#[derive(Debug, Serialize)]
pub struct Link {
    pub label: String,
    /// Section ID when local; an external URL or an unbundled repository path otherwise.
    pub target: String,
    pub local: bool,
}

struct Embedded {
    section: Section,
    search_body: &'static str,
    aliases: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/guides.rs"));

pub struct Bundle {
    build: Build,
    entries: Vec<Entry>,
}

struct Entry {
    section: Section,
    title: BTreeSet<String>,
    guide: BTreeSet<String>,
    body: BTreeSet<String>,
    alias: BTreeSet<String>,
}

static BUNDLE: LazyLock<Bundle> = LazyLock::new(|| Bundle {
    build: Build {
        schema: 1,
        digest: CORPUS_DIGEST.to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
    },
    entries: embedded_sections()
        .into_iter()
        .map(
            |Embedded {
                 section,
                 search_body,
                 aliases,
             }| Entry {
                title: words(&section.title),
                guide: words(&section.guide_title),
                body: words(search_body),
                alias: words(aliases),
                section,
            },
        )
        .collect(),
});

pub fn bundle() -> &'static Bundle {
    &BUNDLE
}

impl Bundle {
    pub fn build(&self) -> &Build {
        &self.build
    }

    /// In guide index order. The root ID is the guide's file stem.
    pub fn guides(&self) -> Vec<&Section> {
        self.entries
            .iter()
            .map(|e| &e.section)
            .filter(|s| !s.id.contains('#'))
            .collect()
    }

    /// A guide's introduction and sections in Markdown source order.
    pub fn sections(&self, guide_id: &str) -> Vec<&Section> {
        self.entries
            .iter()
            .map(|e| &e.section)
            .filter(|s| s.id.split('#').next() == Some(guide_id))
            .collect()
    }

    pub fn open(&self, id: &str) -> Option<&Section> {
        self.entries
            .iter()
            .find(|e| e.section.id == id)
            .map(|e| &e.section)
    }

    /// Every meaningful word must match. Aliases outrank section headings, then guide titles,
    /// then body text. Ties are sorted by ID rather than runtime or platform state.
    pub fn search(&self, query: &str) -> Vec<&Section> {
        let query = words(query);
        if query.is_empty() {
            return Vec::new();
        }
        let mut results: Vec<_> = self
            .entries
            .iter()
            .filter_map(|entry| Some((entry.score(&query)?, &entry.section)))
            .collect();
        results.sort_unstable_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
        results.into_iter().map(|(_, section)| section).collect()
    }
}

impl Entry {
    fn score(&self, query: &BTreeSet<String>) -> Option<usize> {
        query.iter().try_fold(0, |total, word| {
            let weight = if self.alias.contains(word) {
                32
            } else if self.title.contains(word) {
                12
            } else if self.guide.contains(word) {
                6
            } else if self.body.contains(word) {
                1
            } else {
                return None;
            };
            Some(total + weight)
        })
    }
}

fn words(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .filter(|word| {
            !matches!(
                word.as_str(),
                "a" | "about"
                    | "an"
                    | "are"
                    | "can"
                    | "do"
                    | "how"
                    | "i"
                    | "in"
                    | "is"
                    | "of"
                    | "the"
                    | "to"
                    | "what"
                    | "where"
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_questions_reach_the_section_that_answers_them() {
        let guides = bundle();
        for (query, id) in [
            ("How do I change the Theme?", "appearance#corral-app"),
            ("inbox KINDS", "inbox#items"),
            ("handoff", "inbox#items"),
            ("schedule", "automations#triggers-and-utc-timing"),
        ] {
            assert_eq!(
                guides.search(query).first().map(|s| s.id.as_str()),
                Some(id)
            );
        }
        assert!(guides.search("schedule zephyrzyx").is_empty());
        let parent = guides
            .open("pi-panels#working-indicator-tool-calls-and-javascript-cells")
            .unwrap();
        let child = guides.open("pi-panels#working-indicator").unwrap();
        assert!(parent.markdown.contains(&child.markdown));
    }

    #[test]
    fn local_links_target_embedded_sections_and_external_links_are_labeled() {
        let bundle = bundle();
        for (id, local, target) in [
            (
                "build-sessions",
                true,
                "external-harnesses#start-build-or-code",
            ),
            ("pi-panels#layout", true, "pi-panels#main-views"),
            (
                "appearance#presets-and-terminal-limits",
                false,
                "packages/corral-pi/assets/themes/README.md",
            ),
        ] {
            let section = bundle.open(id).unwrap();
            let link = section
                .links
                .iter()
                .find(|l| l.local == local && l.target.ends_with(target))
                .unwrap();
            if local {
                assert!(bundle.open(&link.target).is_some());
                assert!(section.markdown.contains(&format!("guide:{target}")));
            } else {
                if let Some(revision) = option_env!("CORRAL_GUIDES_SOURCE_REVISION") {
                    assert_eq!(
                        link.target,
                        format!("https://github.com/pawissanutt/corral/blob/{revision}/{target}")
                    );
                } else {
                    assert_eq!(link.target, target);
                }
                assert!(section.markdown.contains("(external"));
            }
        }
    }
}
