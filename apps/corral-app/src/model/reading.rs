//! How written Markdown reads on this device: Quiet or Colorful Markdown, review cues, and the
//! owner's personal word and phrase marks (`docs/contracts/reading-marks-v1`). Pure; stored by
//! `state::reading`, drawn by `screens::markdown` and the palette tokens of `model::palette`.
//!
//! Every choice here is presentation only: it never changes stored text, what is copied or
//! what is sent to a model.

use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};

#[path = "reading/marks.rs"]
pub mod marks;
#[path = "reading/syntax.rs"]
pub mod syntax;

/// How Markdown's own structure is coloured. Quiet keeps the body's ink with typographic cues
/// (the look before reading themes); Colorful draws headings, links, quotes, bullets, rules and
/// inline code in the palette's Markdown accents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarkdownStyle {
    #[default]
    Quiet,
    Colorful,
}

impl MarkdownStyle {
    pub fn slug(self) -> &'static str {
        match self {
            Self::Quiet => "quiet",
            Self::Colorful => "colorful",
        }
    }

    /// The stored word; anything else, nothing included, is Quiet.
    pub fn from_slug(slug: Option<&str>) -> Self {
        match slug.map(str::trim) {
            Some("colorful") => Self::Colorful,
            _ => Self::Quiet,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Quiet => "Quiet",
            Self::Colorful => "Colorful",
        }
    }
}

/// This device's reading choices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reading {
    pub markdown: MarkdownStyle,
    /// Whether `Decision:`, `Warning:`, `Blocker:` and `Next step:` labels are marked.
    pub cues: bool,
    /// The effective personal phrases, in the owner's order and casing.
    pub phrases: Vec<String>,
}

impl Default for Reading {
    fn default() -> Self {
        Self {
            markdown: MarkdownStyle::Quiet,
            cues: true,
            phrases: Vec::new(),
        }
    }
}

/// The stored word for the cues switch; anything but `off` is on.
pub fn cues_from_slug(slug: Option<&str>) -> bool {
    slug.map(str::trim) != Some("off")
}

pub fn cues_slug(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// At most this many personal phrases.
pub const MAX_PHRASES: usize = 32;
/// A phrase holds at most this many Unicode scalar values after trimming.
pub const MAX_PHRASE_SCALARS: usize = 64;

/// Why the editor refuses a phrase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhraseError {
    Empty,
    TooLong,
    /// A control character or a line or paragraph separator.
    Control,
    /// The list already holds this phrase (ignoring case).
    Duplicate,
    /// The list already holds [`MAX_PHRASES`].
    Full,
}

impl PhraseError {
    pub fn sentence(self) -> &'static str {
        match self {
            Self::Empty => "Type a word or phrase.",
            Self::TooLong => "A phrase can be at most 64 characters.",
            Self::Control => "A phrase cannot hold tabs, line breaks or other control characters.",
            Self::Duplicate => "That phrase is already marked.",
            Self::Full => "At most 32 phrases can be marked.",
        }
    }
}

/// `entry` as a phrase: its leading and trailing U+0020 spaces trimmed (other white space
/// stays literal), refused when empty, longer than [`MAX_PHRASE_SCALARS`] or holding a `Cc`,
/// `Zl` or `Zp` character. Never truncated.
pub fn phrase(entry: &str) -> Result<String, PhraseError> {
    let trimmed = entry.trim_matches(' ');
    if trimmed.is_empty() {
        return Err(PhraseError::Empty);
    }
    if trimmed.chars().any(|c| {
        matches!(
            c.general_category(),
            GeneralCategory::Control
                | GeneralCategory::LineSeparator
                | GeneralCategory::ParagraphSeparator
        )
    }) {
        return Err(PhraseError::Control);
    }
    if trimmed.chars().count() > MAX_PHRASE_SCALARS {
        return Err(PhraseError::TooLong);
    }
    Ok(trimmed.to_owned())
}

/// `list` with `entry` added at its end, or why it cannot be.
pub fn add_phrase(list: &[String], entry: &str) -> Result<Vec<String>, PhraseError> {
    let entry = phrase(entry)?;
    let key = marks::folded(&entry);
    if list.iter().any(|kept| marks::folded(kept) == key) {
        return Err(PhraseError::Duplicate);
    }
    if list.len() >= MAX_PHRASES {
        return Err(PhraseError::Full);
    }
    let mut out = list.to_vec();
    out.push(entry);
    Ok(out)
}

/// A stored list read tolerantly: only its first [`MAX_PHRASES`] entries are inspected,
/// invalid and non-string ones skipped, and only the first of each case-folded phrase kept.
pub fn effective_phrases(stored: &serde_json::Value) -> Vec<String> {
    let Some(entries) = stored.as_array() else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    let mut keys: Vec<Vec<char>> = Vec::new();
    for entry in entries.iter().take(MAX_PHRASES) {
        let Some(Ok(phrase)) = entry.as_str().map(phrase) else {
            continue;
        };
        let key = marks::folded(&phrase);
        if !keys.contains(&key) {
            keys.push(key);
            out.push(phrase);
        }
    }
    out
}

/// The stored phrase list read from Storage's JSON text.
pub fn phrases_from_json(stored: Option<&str>) -> Vec<String> {
    stored
        .and_then(|json| serde_json::from_str(json).ok())
        .map(|value| effective_phrases(&value))
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "reading_tests.rs"]
mod tests;
