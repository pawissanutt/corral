//! Settings › Help: Corral's guides as built into the app (`corral_guides`), searched and read
//! on this device alone. Nothing here asks corrald or names a workspace or project: the same
//! guides read connected, paired or not, in the preview and with no daemon at all.

use corral_guides::{Bundle, Link, Section};

/// The scheme a guide's own links carry in its Markdown: `guide:<section id>`.
pub const SCHEME: &str = "guide:";

/// The search field's test id, which `AppState::focus_to` names to give it the keys.
pub const FIELD: &str = "field-help";

/// What Help shows: the words searched, and the section read with the ones read before it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct State {
    /// The search field's words.
    pub query: String,
    /// The section read, by id; `None` lists the guides or the search's results.
    pub open: Option<String>,
    /// Sections read before the open one, oldest first, so Back retraces followed links.
    pub trail: Vec<String>,
}

impl State {
    /// Reads `id`, keeping the section read until now to go back to.
    pub fn open(&mut self, id: &str) {
        if let Some(was) = self.open.replace(id.to_owned())
            && was != id
        {
            self.trail.push(was);
        }
    }

    /// Back one section, or to the list from the first; whether a section was open.
    pub fn back(&mut self) -> bool {
        if self.open.is_none() {
            return false;
        }
        self.open = self.trail.pop();
        true
    }

    /// Searches for `query`, leaving any section read for the list.
    pub fn search(&mut self, query: &str) {
        self.query = query.to_owned();
        self.open = None;
        self.trail.clear();
    }
}

/// What the list shows for the words searched.
pub enum Listing<'a> {
    /// No words: every guide, by its introduction.
    Guides(Vec<&'a Section>),
    /// The sections the words find, best first.
    Found(Vec<&'a Section>),
    /// Words that find nothing.
    Nothing,
}

/// The list for `query`.
pub fn listing<'a>(bundle: &'a Bundle, query: &str) -> Listing<'a> {
    if query.trim().is_empty() {
        return Listing::Guides(bundle.guides());
    }
    let found = bundle.search(query);
    if found.is_empty() {
        Listing::Nothing
    } else {
        Listing::Found(found)
    }
}

/// A section as the reader shows it.
pub struct Reading<'a> {
    pub section: &'a Section,
    /// Every section of its guide, the introduction first, to move between headings.
    pub headings: Vec<&'a Section>,
    /// Its links to other sections, each with its index in `Section.links`.
    pub local: Vec<(usize, &'a Link)>,
}

/// The section `id`, if the guides hold it.
pub fn reading<'a>(bundle: &'a Bundle, id: &str) -> Option<Reading<'a>> {
    let section = bundle.open(id)?;
    let headings = bundle.sections(guide_id(&section.id));
    let local = section
        .links
        .iter()
        .enumerate()
        .filter(|(_, link)| link.local)
        .collect();
    Some(Reading {
        section,
        headings,
        local,
    })
}

/// The guide a section id belongs to: `<guide>` is its introduction, `<guide>#<heading>` the
/// rest.
pub fn guide_id(id: &str) -> &str {
    id.split_once('#').map_or(id, |(guide, _)| guide)
}

/// The section a guide's own link names, from its `guide:` destination.
pub fn link_target(url: &str) -> Option<&str> {
    url.strip_prefix(SCHEME).filter(|id| !id.is_empty())
}

/// A row's title: the guide's for its introduction, else the guide's and the section's.
pub fn title(section: &Section) -> String {
    if section.title.is_empty() || section.title == section.guide_title {
        section.guide_title.clone()
    } else {
        format!("{} › {}", section.guide_title, section.title)
    }
}

/// A row's line under its title: the section's first line of prose, its Markdown marks left
/// out, or nothing when it opens with a list, table, fence or heading.
pub fn summary(section: &Section) -> String {
    let Some(line) = section
        .markdown
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
    else {
        return String::new();
    };
    if line.starts_with(['#', '|', '`', '~', '<', '-', '*', '>']) {
        return String::new();
    }
    // A link reads as its words: `[words](destination)` keeps `words`.
    let mut words = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find("](") {
        words.push_str(&rest[..at]);
        rest = &rest[at + 2..];
        rest = rest.find(')').map_or("", |end| &rest[end + 1..]);
    }
    words.push_str(rest);
    words
        .chars()
        .filter(|c| !matches!(c, '*' | '_' | '`' | '['))
        .collect()
}

/// Which guides these are, for a report: schema, release and the start of the corpus digest.
pub fn build_line(bundle: &Bundle) -> String {
    let build = bundle.build();
    let digest: String = build.digest.chars().take(12).collect();
    format!(
        "Guides from Corral {} · schema {} · {digest}",
        build.version, build.schema
    )
}
