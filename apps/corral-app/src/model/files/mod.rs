//! A project file opened in context: which project, which version, which file and which lines,
//! as a page over the place it was opened from (`Route::File`). The source page stays where it
//! was under it, so leaving the preview returns to it unchanged. Its address names the version
//! exactly (`file/<project>/commit/<sha>/<path>?lines=16-20`), so a copied link shows the same
//! bytes however the branch has moved since; only a live worktree's link is mutable, and it says
//! so. A branch or a session's checkout is resolved once when opened and the page is then pinned
//! to what it resolved to.

pub mod browse;
pub mod mention;
pub mod preview;

use corral_protocol::detail::{FileLineRange, FileSource, FileVersionSelection};

use crate::model::address::{escape_part, unescape};

/// The first segment of a file's address.
pub const FILE: &str = "file";
/// The most lines a preview asks for around the requested ones, before and after.
pub const CONTEXT: u32 = 4;

/// The version a file is read at.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Version {
    /// An immutable commit: the same bytes whenever it is opened.
    Commit(String),
    /// A task run's dedicated worktree as it is now, at the checkout lifetime `identity` names:
    /// its bytes change while the run works.
    Live { session: String, identity: String },
    /// The project checkout's HEAD, resolved to a commit when opened.
    Head,
    /// A local branch's tip, resolved to a commit when opened.
    Branch(String),
    /// A task run's dedicated worktree, resolved to its current checkout when opened.
    Worktree(String),
}

impl Version {
    /// The exact source corrald reads, once resolved.
    pub fn source(&self) -> Option<FileSource> {
        match self {
            Version::Commit(sha) => Some(FileSource::Commit { sha: sha.clone() }),
            Version::Live { session, identity } => Some(FileSource::Worktree {
                session: session.clone(),
                identity: identity.clone(),
            }),
            Version::Head | Version::Branch(_) | Version::Worktree(_) => None,
        }
    }

    /// What corrald resolves to an exact source, while unresolved.
    pub fn selection(&self) -> Option<FileVersionSelection> {
        match self {
            Version::Head => Some(FileVersionSelection::Branch { branch: None }),
            Version::Branch(name) => Some(FileVersionSelection::Branch {
                branch: Some(name.clone()),
            }),
            Version::Worktree(session) => Some(FileVersionSelection::Worktree {
                session: session.clone(),
            }),
            Version::Commit(_) | Version::Live { .. } => None,
        }
    }

    pub fn of(source: &FileSource) -> Version {
        match source {
            FileSource::Commit { sha } => Version::Commit(sha.clone()),
            FileSource::Worktree { session, identity } => Version::Live {
                session: session.clone(),
                identity: identity.clone(),
            },
        }
    }

    /// Whether the bytes it names can change: a live worktree, or a selection not yet pinned.
    pub fn mutable(&self) -> bool {
        !matches!(self, Version::Commit(_))
    }

    /// How the version reads beside the project: a short commit, the live worktree's session, or
    /// the selection still being resolved.
    pub fn label(&self) -> String {
        match self {
            Version::Commit(sha) => short(sha).to_owned(),
            Version::Live { session, .. } => format!("live worktree {session}"),
            Version::Head => "HEAD".into(),
            Version::Branch(name) => name.clone(),
            Version::Worktree(session) => format!("worktree {session}"),
        }
    }

    fn segments(&self) -> String {
        match self {
            Version::Commit(sha) => format!("commit/{}", escape_part(sha)),
            Version::Live { session, identity } => {
                format!("live/{}/{}", escape_part(session), escape_part(identity))
            }
            Version::Head => "head".into(),
            Version::Branch(name) => format!("branch/{}", escape_part(name)),
            Version::Worktree(session) => format!("worktree/{}", escape_part(session)),
        }
    }

    /// The version its segments name, and what follows them.
    fn parse(rest: &str) -> Option<(Version, &str)> {
        let (kind, rest) = rest.split_once('/')?;
        Some(match kind {
            "commit" => {
                let (sha, rest) = take(rest)?;
                // SHA-1 or SHA-256 object names, as corrald accepts them.
                if !matches!(sha.len(), 40 | 64) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                (Version::Commit(sha.to_ascii_lowercase()), rest)
            }
            "live" => {
                let (session, rest) = take(rest)?;
                let (identity, rest) = take(rest)?;
                (Version::Live { session, identity }, rest)
            }
            "head" => (Version::Head, rest),
            "branch" => {
                let (name, rest) = take(rest)?;
                (Version::Branch(name), rest)
            }
            "worktree" => {
                let (session, rest) = take(rest)?;
                (Version::Worktree(session), rest)
            }
            _ => return None,
        })
    }
}

/// The first segment of `rest`, unescaped and not empty, and what follows it.
fn take(rest: &str) -> Option<(String, &str)> {
    let (part, after) = rest.split_once('/')?;
    Some((unescape(part).filter(|part| !part.is_empty())?, after))
}

/// A commit's short form, as Git shows it.
pub fn short(sha: &str) -> &str {
    &sha[..sha.floor_char_boundary(sha.len().min(7))]
}

/// What a mention leaves to the owner before a file shows: never guessed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ask {
    /// The text records no version: say so, and read the current one only when asked.
    Version,
    /// The same for a file name, which then asks which file of that name it is.
    VersionThenName,
    /// A file name, or a path not at the version: which of the files of that name it is.
    Name,
}

impl Ask {
    fn word(self) -> &'static str {
        match self {
            Ask::Version => "version",
            Ask::VersionThenName => "version-name",
            Ask::Name => "name",
        }
    }
}

/// One file of one project at one version, with the lines asked for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FileTarget {
    pub project: String,
    pub version: Version,
    /// Repository-relative, `/`-separated.
    pub path: String,
    /// One-based, inclusive.
    pub lines: Option<(u32, u32)>,
    /// What is asked before the file shows; None shows it.
    pub ask: Option<Ask>,
}

impl FileTarget {
    pub fn new(project: &str, version: Version, path: &str, lines: Option<(u32, u32)>) -> Self {
        FileTarget {
            project: project.to_owned(),
            version,
            path: path.trim_matches('/').to_owned(),
            lines: lines.map(|(start, end)| (start.max(1), end.max(start.max(1)))),
            ask: None,
        }
    }

    /// Whether the text it came from records no version, still to be asked about.
    pub fn unrecorded(&self) -> bool {
        matches!(self.ask, Some(Ask::Version | Ask::VersionThenName))
    }

    /// The same file with `ask` asked before it shows.
    pub fn asking(&self, ask: Option<Ask>) -> FileTarget {
        FileTarget {
            ask,
            ..self.clone()
        }
    }

    /// The file `path` names, at this target's version with its lines, shown as it is.
    pub fn chosen(&self, path: &str) -> FileTarget {
        FileTarget::new(&self.project, self.version.clone(), path, self.lines)
    }

    /// The file's name, its last path segment.
    pub fn name(&self) -> &str {
        self.path
            .rsplit_once('/')
            .map_or(&self.path, |(_, name)| name)
    }

    /// The folder it is in, empty at the root.
    pub fn folder(&self) -> &str {
        self.path.rsplit_once('/').map_or("", |(folder, _)| folder)
    }

    /// The same file and lines at another version.
    pub fn at(&self, version: Version) -> FileTarget {
        FileTarget {
            version,
            ..self.clone()
        }
    }

    /// The same file at the same version from its first line.
    pub fn from_start(&self) -> FileTarget {
        FileTarget {
            lines: None,
            ..self.clone()
        }
    }

    /// The requested lines as corrald's range.
    pub fn range(&self) -> Option<FileLineRange> {
        self.lines.map(|(start, end)| FileLineRange { start, end })
    }

    /// The lines read around the requested ones: a few more on each side, never more than
    /// corrald previews at once. None reads the file's first lines.
    pub fn context(&self) -> Option<FileLineRange> {
        use corral_protocol::detail::FILE_PREVIEW_LINES_MAX;
        let (start, end) = self.lines?;
        let from = start.saturating_sub(CONTEXT).max(1);
        let to = end
            .saturating_add(CONTEXT)
            .min(from.saturating_add(FILE_PREVIEW_LINES_MAX - 1));
        Some(FileLineRange {
            start: from,
            end: to,
        })
    }

    /// The address's path, without a leading slash.
    pub fn path(&self) -> String {
        let mut path = format!(
            "{FILE}/{}/{}/{}",
            escape_part(&self.project),
            self.version.segments(),
            self.path
                .split('/')
                .map(escape_part)
                .collect::<Vec<_>>()
                .join("/")
        );
        let mut query = Vec::new();
        match self.lines {
            Some((start, end)) if start == end => query.push(format!("lines={start}")),
            Some((start, end)) => query.push(format!("lines={start}-{end}")),
            None => {}
        }
        if let Some(ask) = self.ask {
            query.push(format!("ask={}", ask.word()));
        }
        if !query.is_empty() {
            path.push('?');
            path.push_str(&query.join("&"));
        }
        path
    }

    /// The target an address names after its first segment (`<project>/<version>/<path>`).
    pub fn parse(rest: &str, query: &str) -> Option<FileTarget> {
        let (project, rest) = rest.split_once('/')?;
        let project = unescape(project).filter(|project| !project.is_empty())?;
        let (version, rest) = Version::parse(rest)?;
        let path = rest
            .trim_end_matches('/')
            .split('/')
            .map(|part| unescape(part).filter(|part| valid_segment(part)))
            .collect::<Option<Vec<_>>>()?
            .join("/");
        if path.is_empty() {
            return None;
        }
        let lines = query
            .split('&')
            .find_map(|pair| pair.strip_prefix("lines="))
            .and_then(parse_lines);
        let ask = query
            .split('&')
            .find_map(|pair| pair.strip_prefix("ask="))
            .and_then(|word| match word {
                "version" => Some(Ask::Version),
                "version-name" => Some(Ask::VersionThenName),
                "name" => Some(Ask::Name),
                _ => None,
            });
        Some(FileTarget {
            project,
            version,
            path,
            lines,
            ask,
        })
    }

    /// How the requested lines read: `:18`, `:16-20`, nothing for the whole file.
    pub fn line_suffix(&self) -> String {
        match self.lines {
            Some((start, end)) if start == end => format!(":{start}"),
            Some((start, end)) => format!(":{start}-{end}"),
            None => String::new(),
        }
    }
}

fn valid_segment(part: &str) -> bool {
    !part.is_empty() && part != "." && part != ".." && !part.contains(['/', '\\', '\0'])
}

fn parse_lines(text: &str) -> Option<(u32, u32)> {
    let (start, end) = text.split_once('-').unwrap_or((text, text));
    let (start, end) = (start.parse::<u32>().ok()?, end.parse::<u32>().ok()?);
    (start >= 1 && end >= start).then_some((start, end))
}

/// A file link as written: the file it names and, for an absolute URL, the origin it is on.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FileLink {
    pub target: FileTarget,
    /// `https://host:port`, lower-case; none for a rooted address (`/file/…`).
    pub origin: Option<String>,
}

impl FileLink {
    /// Whether it opens in place here: a rooted address, or a URL on this page's own origin.
    /// A link to another Corral keeps its destination: its project names that host's project.
    pub fn opens_here(&self, here: Option<&str>) -> bool {
        match &self.origin {
            None => true,
            Some(origin) => here.and_then(self::origin).as_ref() == Some(origin),
        }
    }
}

/// A URL's scheme and authority (`https://host:port`), lower-case.
pub fn origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    // Userinfo, a backslash (a browser reads it as `/`) or blanks make the host ambiguous:
    // such a URL names no origin here rather than one a browser would not go to.
    if authority.contains(['@', '\\'])
        || authority
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let (scheme, host) = (scheme.to_ascii_lowercase(), authority.to_ascii_lowercase());
    // A scheme's default port names the same origin as no port.
    let host = match (scheme.as_str(), host.rsplit_once(':')) {
        ("https", Some((name, "443"))) | ("http", Some((name, "80"))) => name.to_owned(),
        _ => host,
    };
    (!scheme.is_empty() && !host.is_empty()).then(|| format!("{scheme}://{host}"))
}

/// The app's file links in `text`: rooted addresses (`/file/…`) and http(s) URLs naming one.
/// Each once, in order.
pub fn links_in(text: &str) -> Vec<FileLink> {
    let mut found: Vec<FileLink> = Vec::new();
    let words = text.split(|c: char| {
        c.is_whitespace() || matches!(c, '(' | ')' | '<' | '>' | '[' | ']' | '"' | '\'' | '`')
    });
    for word in words {
        let word = word.trim_end_matches(['.', ',', ';', ':', '!', '?']);
        if let Some(found_link) = link(word)
            && !found.contains(&found_link)
        {
            found.push(found_link);
        }
    }
    found
}

/// The file an app link names: a rooted `/file/…` address, or an http(s) URL whose path is one.
pub fn link(url: &str) -> Option<FileLink> {
    if url.contains('\\') {
        return None;
    }
    let (path, origin) = if url.starts_with('/') && !url.starts_with("//") {
        (url, None)
    } else {
        let (scheme, rest) = url.split_once("://")?;
        if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
            return None;
        }
        (&rest[rest.find('/')?..], Some(self::origin(url)?))
    };
    let path = path.split_once('#').map_or(path, |(path, _)| path);
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let rest = path
        .strip_prefix('/')?
        .strip_prefix(FILE)?
        .strip_prefix('/')?;
    let target = FileTarget::parse(rest, query)?;
    Some(FileLink { target, origin })
}

#[cfg(test)]
mod tests;
