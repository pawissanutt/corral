//! The marked spans of one projected block of prose (a paragraph, heading or table cell), as
//! `docs/contracts/reading-marks-v1` specifies them: a review cue's label at the start of a
//! paragraph, then the owner's literal phrases, matched case-insensitively at word boundaries.
//! Offsets are Unicode scalar indices into the block's projected text.

use regex_syntax::hir::{ClassUnicode, ClassUnicodeRange};
use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};

/// What a mark says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Decision,
    Warning,
    Blocker,
    NextStep,
    Personal,
}

impl Kind {
    pub fn slug(self) -> &'static str {
        match self {
            Self::Decision => "decision",
            Self::Warning => "warning",
            Self::Blocker => "blocker",
            Self::NextStep => "next-step",
            Self::Personal => "personal",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        [
            Self::Decision,
            Self::Warning,
            Self::Blocker,
            Self::NextStep,
            Self::Personal,
        ]
        .into_iter()
        .find(|kind| kind.slug() == slug)
    }
}

/// A marked span: scalar indices `start..end` of its block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub start: usize,
    pub end: usize,
    pub kind: Kind,
}

/// The cue labels, lower case, colon included.
const CUES: [(&str, Kind); 4] = [
    ("decision:", Kind::Decision),
    ("warning:", Kind::Warning),
    ("blocker:", Kind::Blocker),
    ("next step:", Kind::NextStep),
];

/// One projected scalar of a block: an opaque one (a link's label, inline code, an image's
/// U+FFFC) counts for offsets and boundaries but no mark starts in or crosses it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scalar {
    pub c: char,
    pub opaque: bool,
}

/// What to mark: whether cues are on, and the effective phrases, folded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marking {
    pub cues: bool,
    phrases: Vec<Vec<char>>,
}

impl Marking {
    pub fn new(cues: bool, phrases: &[String]) -> Self {
        Self {
            cues,
            phrases: phrases.iter().map(|phrase| folded(phrase)).collect(),
        }
    }

    /// Whether nothing can be marked.
    pub fn is_off(&self) -> bool {
        !self.cues && self.phrases.is_empty()
    }

    /// The marks of a block, in order and never overlapping. `cue_start` says whether the block
    /// is a paragraph, where a cue may lead.
    pub fn marks(&self, text: &[Scalar], cue_start: bool) -> Vec<Mark> {
        let mut out = Vec::new();
        let cue = if self.cues && cue_start {
            cue(text)
        } else {
            None
        };
        out.extend(cue);
        if self.phrases.is_empty() {
            return out;
        }
        let folded: Vec<char> = text.iter().map(|s| fold(s.c)).collect();
        let mut at = 0;
        while at < text.len() {
            let best = self
                .phrases
                .iter()
                .filter(|phrase| phrase_at(text, &folded, at, phrase))
                .map(Vec::len)
                .filter(|len| cue.is_none_or(|cue| at + len <= cue.start || at >= cue.end))
                .fold(None, |best: Option<usize>, len| {
                    Some(best.map_or(len, |best| best.max(len)))
                });
            match best {
                Some(len) => {
                    out.push(Mark {
                        start: at,
                        end: at + len,
                        kind: Kind::Personal,
                    });
                    at += len;
                }
                None => at += 1,
            }
        }
        out.sort_by_key(|mark| mark.start);
        out
    }
}

/// The cue label leading `text`, after leading white space that is neither a break nor opaque.
fn cue(text: &[Scalar]) -> Option<Mark> {
    let start = text
        .iter()
        .position(|s| s.opaque || s.c == '\n' || !s.c.is_whitespace())?;
    CUES.iter().find_map(|(label, kind)| {
        let len = label.chars().count();
        let span = text.get(start..start + len)?;
        let hit = span
            .iter()
            .zip(label.chars())
            .all(|(s, l)| !s.opaque && s.c.to_ascii_lowercase() == l);
        hit.then_some(Mark {
            start,
            end: start + len,
            kind: *kind,
        })
    })
}

/// Whether `phrase` (folded) matches at `at`: over prose alone, with no word character just
/// outside either end.
fn phrase_at(text: &[Scalar], folded: &[char], at: usize, phrase: &[char]) -> bool {
    let end = at + phrase.len();
    end <= text.len()
        && folded[at..end] == *phrase
        && text[at..end].iter().all(|s| !s.opaque)
        && (at == 0 || !is_word(text[at - 1].c))
        && text.get(end).is_none_or(|s| !is_word(s.c))
}

/// A word character: a letter, mark, number or connector punctuation.
pub fn is_word(c: char) -> bool {
    match c.general_category_group() {
        GeneralCategoryGroup::Letter
        | GeneralCategoryGroup::Mark
        | GeneralCategoryGroup::Number => true,
        _ => c.general_category() == unicode_properties::GeneralCategory::ConnectorPunctuation,
    }
}

/// `c` under default simple case folding: one representative of the characters it folds
/// together with, independent of locale (no multi-character expansion).
pub fn fold(c: char) -> char {
    // The representative is the least character of the fold's orbit, so an ASCII letter's is
    // its capital (`k`, `K` and the Kelvin sign all fold to `K`).
    if c.is_ascii() {
        return c.to_ascii_uppercase();
    }
    let mut class = ClassUnicode::new([ClassUnicodeRange::new(c, c)]);
    if class.try_case_fold_simple().is_err() {
        return c;
    }
    class.ranges().first().map_or(c, ClassUnicodeRange::start)
}

/// `text` folded scalar by scalar.
pub fn folded(text: &str) -> Vec<char> {
    text.chars().map(fold).collect()
}
