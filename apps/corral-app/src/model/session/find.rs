//! Find in the loaded conversation: case-insensitive words over the messages this device has
//! read (the newest page and any earlier pages already loaded), counted and walked one match at
//! a time (`3 of 12`), with the current match's message, item and a short excerpt so the view
//! can bring it into sight. Nothing is read for a search: what is not loaded is said to be
//! unsearched, never scanned in the background.

use crate::model::hue::Hue;
use crate::model::text::{Rich, flat, span};

use super::transcript::{MessageItem, MessageKind, Transcript};

/// Matches counted at most; past it the count says `999+`.
pub const MAX_HITS: usize = 999;
/// Characters of context on each side of the match in its excerpt.
const CONTEXT: usize = 48;

/// One match: the message it is in, the item of that message, and its byte range in the
/// item's searched text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub anchor: String,
    pub item: usize,
    pub start: usize,
    pub end: usize,
}

/// The current match, as the find bar shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The message's anchor: the transcript brings this message into view.
    pub anchor: String,
    /// The item's stable key when the message has one, for a finer reveal.
    pub key: Option<String>,
    /// `you`, `build`, `a2`.
    pub author: String,
    /// The words around the match on one line, the match bold.
    pub excerpt: Rich,
}

/// A search of the loaded transcript.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptFind {
    /// `3 of 12`, `no matches`, `1 of 999+`.
    pub count: String,
    pub total: usize,
    /// More matches exist than are counted.
    pub capped: bool,
    pub current: Option<usize>,
    pub found: Option<Found>,
    /// What the search did not cover because it is not loaded or not shown.
    pub note: Option<String>,
}

/// The searched text of each item of a message, by item index: words as shown (prose,
/// thinking, a tool's line, quiet rows, cards, questions and answers). Data opened under rows
/// (arguments, output) is not part of the conversation's words.
fn item_texts(items: &[MessageItem]) -> Vec<(usize, String)> {
    items
        .iter()
        .enumerate()
        .filter_map(|(n, item)| {
            let text = match item {
                MessageItem::Paragraph(rich) => flat(rich),
                MessageItem::Prose(prose) => prose.markdown.clone(),
                MessageItem::Thinking(thinking) => thinking.text.clone(),
                MessageItem::Tool(tool) => [&tool.name, &tool.summary, &tool.outcome]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" "),
                MessageItem::Marker(marker) => marker.words.clone(),
                MessageItem::Card(card) => format!("{}\n{}", card.title, card.text),
                MessageItem::Question(card) => format!("{}\n{}", card.label, card.question),
                MessageItem::Answered(answered) => answered
                    .answers
                    .iter()
                    .map(|answer| format!("{}\n{}", answer.question, answer.choice))
                    .collect::<Vec<_>>()
                    .join("\n"),
                MessageItem::Divider(divider) => divider.words.clone(),
                MessageItem::Group(_)
                | MessageItem::Cell(_)
                | MessageItem::Build(_)
                | MessageItem::Picture(_) => return None,
            };
            (!text.is_empty()).then_some((n, text))
        })
        .collect()
}

/// Whether an item shows only its beginning, so its rest went unsearched.
fn preview_only(item: &MessageItem) -> bool {
    match item {
        MessageItem::Prose(prose) => prose.more.size().is_some(),
        MessageItem::Thinking(thinking) => thinking.more.size().is_some(),
        _ => false,
    }
}

/// `text` lower-cased, with the byte of `text` each byte of the result came from (one more
/// entry for the end), so a match in the folded text maps back to the original.
fn folded(text: &str) -> (String, Vec<usize>) {
    let mut out = String::with_capacity(text.len());
    let mut from = Vec::with_capacity(text.len() + 1);
    for (at, c) in text.char_indices() {
        for lower in c.to_lowercase() {
            let before = out.len();
            out.push(lower);
            from.extend(std::iter::repeat_n(at, out.len() - before));
        }
    }
    from.push(text.len());
    (out, from)
}

/// Where `query` occurs in `text`, ignoring case, as byte ranges of `text` on char boundaries.
pub fn matches(text: &str, query: &str) -> Vec<(usize, usize)> {
    let (needle, _) = folded(query);
    if needle.is_empty() {
        return Vec::new();
    }
    let (hay, from) = folded(text);
    hay.match_indices(needle.as_str())
        .filter_map(|(at, found)| {
            let start = *from.get(at)?;
            let mut end = *from.get(at + found.len())?;
            // A match ending inside one character's lower-case expansion keeps that character.
            if end <= start {
                end = start + text[start..].chars().next()?.len_utf8();
            }
            Some((start, end))
        })
        .collect()
}

/// The words around `start..end` on one line, the match bold in the owner's hue.
fn excerpt(text: &str, start: usize, end: usize) -> Rich {
    let one_line = |part: &str| part.replace(['\n', '\r', '\t'], " ");
    let before: String = {
        let head = &text[..start];
        let skip = head.chars().count().saturating_sub(CONTEXT);
        let kept: String = head.chars().skip(skip).collect();
        if skip > 0 { format!("…{kept}") } else { kept }
    };
    let after: String = {
        let tail = &text[end..];
        let kept: String = tail.chars().take(CONTEXT).collect();
        if tail.chars().count() > CONTEXT {
            format!("{kept}…")
        } else {
            kept
        }
    };
    vec![
        span(one_line(before.trim_start())),
        span(one_line(&text[start..end])).bold().hue(Hue::You),
        span(one_line(after.trim_end())),
    ]
}

impl Transcript {
    /// Every match of `query` in the loaded messages, oldest first, at most `MAX_HITS + 1`.
    pub fn hits(&self, query: &str) -> Vec<Hit> {
        let mut hits = Vec::new();
        for message in &self.messages {
            for (item, text) in item_texts(&message.items) {
                for (start, end) in matches(&text, query) {
                    if hits.len() > MAX_HITS {
                        return hits;
                    }
                    hits.push(Hit {
                        anchor: message.anchor.clone(),
                        item,
                        start,
                        end,
                    });
                }
            }
        }
        hits
    }

    /// What a search of this transcript leaves out: pages not loaded, a page not shown, items
    /// that show only their beginning.
    fn unsearched(&self) -> Option<String> {
        let mut said = Vec::new();
        if self.older.is_some() || self.older_cursor.is_some() {
            said.push("Older messages are not loaded, so they were not searched; load them to search them too.");
        }
        if self.newer.is_some() {
            said.push("Newer messages are not shown, so they were not searched.");
        }
        if self
            .messages
            .iter()
            .flat_map(|message| &message.items)
            .any(preview_only)
        {
            said.push("Some long items show only their beginning; the rest was not searched.");
        }
        (!said.is_empty()).then(|| said.join(" "))
    }

    /// The search of `query` in the loaded messages standing on match `at` (clamped to the
    /// last, so `usize::MAX` stands on the newest); none for an empty query.
    pub fn find(&self, query: &str, at: usize) -> Option<TranscriptFind> {
        if query.trim().is_empty() {
            return None;
        }
        let mut hits = self.hits(query);
        let capped = hits.len() > MAX_HITS;
        hits.truncate(MAX_HITS);
        let total = hits.len();
        let current = (total > 0).then(|| at.min(total - 1));
        let found = current.and_then(|current| {
            let hit = hits.get(current)?;
            let message = self.messages.iter().find(|m| m.anchor == hit.anchor)?;
            let (_, text) = item_texts(&message.items)
                .into_iter()
                .find(|(item, _)| *item == hit.item)?;
            Some(Found {
                anchor: hit.anchor.clone(),
                key: message.keys.get(hit.item).cloned(),
                author: match message.kind {
                    MessageKind::Bubble => "you".to_owned(),
                    MessageKind::Agent | MessageKind::Quiet => message.author.clone(),
                },
                excerpt: excerpt(&text, hit.start, hit.end),
            })
        });
        let plus = if capped { "+" } else { "" };
        Some(TranscriptFind {
            count: match current {
                Some(current) => format!("{} of {total}{plus}", current + 1),
                None => "no matches".into(),
            },
            total,
            capped,
            current,
            found,
            note: self.unsearched(),
        })
    }
}

/// The match `delta` steps from `at` among `total`, wrapping; `at` past the last stands on the
/// last first.
pub fn step(at: usize, total: usize, delta: isize) -> Option<usize> {
    if total == 0 {
        return None;
    }
    let now = at.min(total - 1) as isize;
    Some((now + delta).rem_euclid(total as isize) as usize)
}
