use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use pulldown_cmark::{Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd};
use sha2::{Digest, Sha256};

const INDEX_HEADING: &str = "Installed operator guides";
const GUIDE_DIR: &str = "docs/guide";
const SOURCE_URL: &str = "https://github.com/pawissanutt/corral/blob";
const REVISION_ENV: &str = "CORRAL_GUIDES_SOURCE_REVISION";
const ALIASES: &[(&str, &str)] = &[
    ("appearance#corral-app", "theme themes change theme"),
    ("inbox#items", "inbox kinds handoff"),
    (
        "automations#triggers-and-utc-timing",
        "schedule scheduling automation triggers cron",
    ),
];

fn main() -> Result<()> {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?);
    let repo = manifest.join("../..");
    println!("cargo:rerun-if-env-changed={REVISION_ENV}");
    let revision = match env::var(REVISION_ENV) {
        Ok(sha) => {
            ensure!(
                sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()),
                "{REVISION_ENV} must be a full Git commit SHA"
            );
            Some(sha)
        }
        Err(env::VarError::NotPresent) => None,
        Err(e) => return Err(e).context(REVISION_ENV),
    };
    let mut guides = Vec::new();
    for id in guide_ids(&read(&repo, "README.md")?)? {
        let source = read(&repo, &format!("{id}.md"))?;
        let (headings, links) = parse(&source);
        ensure!(
            headings
                .first()
                .is_some_and(|h| h.level == HeadingLevel::H1),
            "guide {id}.md must begin with a title"
        );
        guides.push((id, source, headings, links));
    }
    let mut ids = BTreeMap::new();
    for (guide, _, headings, _) in &guides {
        // A Markdown reference to the guide's H1 is its introduction (the bare guide ID).
        ids.insert(guide.clone(), guide.clone());
        ids.insert(format!("{guide}#{}", headings[0].anchor), guide.clone());
        for heading in &headings[1..] {
            let id = format!("{guide}#{}", heading.anchor);
            ids.insert(id.clone(), id);
        }
    }
    for &(id, _) in ALIASES {
        ensure!(
            ids.get(id).is_some_and(|resolved| resolved == id),
            "stale guide alias {id}"
        );
    }

    let mut out = String::from("fn embedded_sections() -> Vec<Embedded> { vec![\n");
    for (id, source, headings, links) in &guides {
        for (index, heading) in headings.iter().enumerate() {
            let section = if index == 0 {
                id.clone()
            } else {
                format!("{id}#{}", heading.anchor)
            };
            let range = if index == 0 {
                body_range(source, headings, index)
            } else {
                heading_range(source, headings, index)
            };
            let (markdown, refs) = rewrite(source, range, links, id, &ids, revision.as_deref())
                .with_context(|| format!("guide {section}"))?;
            let search_body = visible_text(&markdown);
            let title = &heading.title;
            let guide_title = &headings[0].title;
            let id = section;
            let aliases = ALIASES
                .iter()
                .find_map(|&(key, words)| (key == id).then_some(words))
                .unwrap_or_default();
            writeln!(
                out,
                "Embedded {{ section: Section {{ id: {id:?}.into(), title: {title:?}.into(), guide_title: {guide_title:?}.into(), markdown: {markdown:?}.into(), links: vec!["
            )?;
            for Reference {
                label,
                target,
                local,
            } in refs
            {
                writeln!(
                    out,
                    "Link {{ label: {label:?}.into(), target: {target:?}.into(), local: {local} }},"
                )?;
            }
            writeln!(
                out,
                "] }}, search_body: {search_body:?}, aliases: {aliases:?} }},"
            )?;
        }
    }
    out.push_str("] }\n");
    let digest = Sha256::digest(out.as_bytes());
    writeln!(out, "const CORPUS_DIGEST: &str = \"{digest:x}\";")?;
    let path = PathBuf::from(env::var("OUT_DIR")?).join("guides.rs");
    fs::write(&path, out).with_context(|| format!("write embedded guides to {}", path.display()))
}

fn read(repo: &Path, file: &str) -> Result<String> {
    let path = repo.join(GUIDE_DIR).join(file);
    println!("cargo:rerun-if-changed={}", path.display());
    let source = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    // Checkouts on different targets must produce the same corpus identity.
    Ok(source.replace("\r\n", "\n"))
}

fn guide_ids(index: &str) -> Result<Vec<String>> {
    let (headings, links) = parse(index);
    let start = headings
        .iter()
        .position(|h| h.title == INDEX_HEADING)
        .with_context(|| format!("missing {INDEX_HEADING:?} in the guide index"))?;
    let range = body_range(index, &headings, start);
    let mut seen = BTreeSet::new();
    let mut ids = Vec::new();
    for link in links.iter().filter(|l| range.contains(&l.span.start)) {
        let id = link.target.strip_suffix(".md").filter(|id| {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        });
        let id = id.with_context(|| format!("not an installed guide filename: {}", link.target))?;
        ensure!(seen.insert(id), "duplicate installed guide {id}");
        ids.push(id.to_owned());
    }
    ensure!(!ids.is_empty(), "no guides listed under {INDEX_HEADING}");
    Ok(ids)
}

fn parser(source: &str) -> Parser<'_> {
    Parser::new_ext(
        source,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
    )
}

struct Heading {
    span: Range<usize>,
    level: HeadingLevel,
    title: String,
    anchor: String,
}

struct SourceLink {
    span: Range<usize>,
    kind: LinkType,
    label: String,
    target: String,
}

fn parse(source: &str) -> (Vec<Heading>, Vec<SourceLink>) {
    let mut headings: Vec<Heading> = Vec::new();
    let mut links = Vec::new();
    let mut heading = None;
    let mut link: Option<SourceLink> = None;
    let mut anchors = BTreeSet::new();
    for (event, span) in parser(source).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                heading = Some(Heading {
                    span,
                    level,
                    title: String::new(),
                    anchor: String::new(),
                });
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some(mut h) = heading.take() {
                    let base = slug(&h.title);
                    h.anchor = base.clone();
                    let mut next = 1;
                    while !anchors.insert(h.anchor.clone()) {
                        h.anchor = format!("{base}-{next}");
                        next += 1;
                    }
                    headings.push(h);
                }
            }
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                ..
            }) => {
                link = Some(SourceLink {
                    span,
                    kind: link_type,
                    target: dest_url.into_string(),
                    label: String::new(),
                });
            }
            Event::End(TagEnd::Link) => links.extend(link.take()),
            Event::Text(text) | Event::Code(text) => {
                if let Some(h) = heading.as_mut() {
                    h.title.push_str(&text);
                }
                if let Some(l) = link.as_mut() {
                    l.label.push_str(&text);
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some(h) = heading.as_mut() {
                    h.title.push(' ');
                }
                if let Some(l) = link.as_mut() {
                    l.label.push(' ');
                }
            }
            _ => {}
        }
    }
    (headings, links)
}

fn body_range(source: &str, headings: &[Heading], index: usize) -> Range<usize> {
    headings[index].span.end
        ..headings
            .get(index + 1)
            .map_or(source.len(), |h| h.span.start)
}

// A section includes its subordinate headings, like a cited Markdown section. The
// guide's bare ID is intentionally just its introduction, with a separate contents list.
fn heading_range(source: &str, headings: &[Heading], index: usize) -> Range<usize> {
    let heading = &headings[index];
    let end = headings[index + 1..]
        .iter()
        .find(|h| h.level <= heading.level)
        .map_or(source.len(), |h| h.span.start);
    heading.span.end..end
}

fn visible_text(markdown: &str) -> String {
    parser(markdown)
        .filter_map(|event| match event {
            Event::Text(text) | Event::Code(text) => Some(text.into_string()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn slug(title: &str) -> String {
    title
        .chars()
        .flat_map(char::to_lowercase)
        .filter_map(|ch| match ch {
            c if c.is_whitespace() => Some('-'),
            c if c.is_alphanumeric() || matches!(c, '-' | '_') => Some(c),
            _ => None,
        })
        .collect()
}

struct Reference {
    label: String,
    target: String,
    local: bool,
}

fn rewrite(
    source: &str,
    range: Range<usize>,
    links: &[SourceLink],
    guide: &str,
    ids: &BTreeMap<String, String>,
    revision: Option<&str>,
) -> Result<(String, Vec<Reference>)> {
    let mut markdown = String::new();
    let mut refs = Vec::new();
    let mut start = range.start;
    for link in links.iter().filter(|link| range.contains(&link.span.start)) {
        let (target, local) = resolve(&link.target, guide, ids, revision)?;
        markdown.push_str(&source[start..link.span.start]);
        let raw = &source[link.span.clone()];
        // Keep Markdown formatting in ordinary inline link labels. Autolinks and references
        // are made inline, so the reader doesn't depend on definitions in another section.
        let label = if link.kind == LinkType::Inline
            && let Some((label, _)) = raw.strip_prefix('[').and_then(|s| s.rsplit_once("]("))
        {
            label.to_owned()
        } else {
            escape_label(&link.label)
        };
        if local {
            write!(markdown, "[{label}](<guide:{target}>)")?;
        } else if external_url(&target) {
            let dest = target.replace('>', "%3E");
            write!(markdown, "[{label}](<{dest}>) (external)")?;
        } else {
            write!(markdown, "{label} (external: `{target}`)")?;
        }
        refs.push(Reference {
            label: link.label.clone(),
            target,
            local,
        });
        start = link.span.end;
    }
    markdown.push_str(&source[start..range.end]);
    Ok((markdown.trim_matches('\n').trim_end().to_owned(), refs))
}

fn escape_label(label: &str) -> String {
    let mut quoted = String::new();
    for ch in label.chars() {
        if ch.is_ascii_punctuation() {
            quoted.push('\\');
        }
        quoted.push(ch);
    }
    quoted
}

fn external_url(href: &str) -> bool {
    href.starts_with("https://") || href.starts_with("http://")
}

fn resolve(
    href: &str,
    guide: &str,
    ids: &BTreeMap<String, String>,
    revision: Option<&str>,
) -> Result<(String, bool)> {
    if external_url(href) {
        return Ok((href.to_owned(), false));
    }
    ensure!(
        !href.contains(':') && !href.starts_with('/'),
        "unsupported guide link destination {href:?}"
    );
    let (path, fragment) = href.split_once('#').unwrap_or((href, ""));
    let src = format!("{guide}.md");
    let path = if path.is_empty() { src.as_str() } else { path };
    let mut parts: Vec<_> = GUIDE_DIR.split('/').collect();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.pop().is_some() => {}
            ".." => bail!("guide link leaves repository: {href}"),
            other => parts.push(other),
        }
    }
    let path = parts.join("/");
    let suffix = if fragment.is_empty() {
        String::new()
    } else {
        format!("#{fragment}")
    };
    if let Some(id) = path
        .strip_prefix("docs/guide/")
        .and_then(|p| p.strip_suffix(".md"))
        && ids.contains_key(id)
    {
        let target = format!("{id}{suffix}");
        let section = ids.get(&target).with_context(|| {
            format!("unknown local guide section {href:?} (resolved to {target})")
        })?;
        return Ok((section.clone(), true));
    }
    let path = format!("{path}{suffix}");
    let target = revision.map_or_else(|| path.clone(), |sha| format!("{SOURCE_URL}/{sha}/{path}"));
    Ok((target, false))
}
