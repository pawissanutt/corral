//! Syntax roles of a language-tagged code fence, each drawn in the palette's `syntax_*` role.
//! The pinned `limn` highlighter lexes the code into token spans; Corral keeps only those spans
//! and maps each token kind onto its own roles, so the palette and the text stay the app's. A
//! language neither `limn` nor the aliases here know (or no language) is `None`, and its code
//! stays plain and readable in the code ink.
//!
//! Pure and linear in the code's length, so a fence streaming in a chat is lexed again on each
//! beat without a cache. The code itself is never changed: roles are byte ranges over it.

use std::ops::Range;

use limn::{Token, TokenKind};

/// What a span of code is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Comment,
    Keyword,
    Function,
    Variable,
    String,
    Number,
    Type,
    Operator,
    Punctuation,
    /// A diff's added or removed line.
    Inserted,
    Deleted,
}

/// Byte ranges of the code in order, not overlapping, on character boundaries.
pub type Spans = Vec<(Range<usize>, Role)>;

/// Grammars `limn` registers only for its own embedding, or that draw nothing: a fence tagged
/// with one stays plain as before.
const NOT_OFFERED: &[&str] = &[
    "plain",
    "bash-args",
    "bash-heredoc",
    "bash-make",
    "rb-heredoc",
];

/// The roles of `code` in `language`, or `None` for a language without a grammar here.
pub fn spans(language: Option<&str>, code: &str) -> Option<Spans> {
    let language = language?.trim().to_ascii_lowercase();
    let language = language.split([' ', '{', ',']).next().unwrap_or_default();
    // Corral's own diff roles: file heads read as comments and hunk heads as keywords, as the
    // review diff draws them.
    if matches!(language, "diff" | "patch") {
        return Some(diff(code));
    }
    let registry = limn::lang::all();
    let grammar = registry.lookup(alias(language))?;
    if NOT_OFFERED.contains(&grammar.name()) {
        return None;
    }
    let mut out = Spans::new();
    limn::each_token(code, Some(grammar), Some(registry), |token| {
        push(&mut out, code, token);
    });
    if language == "xhtml" {
        out = non_ascii_tags(code, out);
    }
    Some(out)
}

/// XML allows a tag name to start with any letter, but `limn`'s HTML grammar opens a tag only
/// on an ASCII one and leaves `<é titre="café"/>` plain. Such tags (outside a comment or
/// string) take their tag, attribute and value roles here; every other tag stays `limn`'s.
fn non_ascii_tags(code: &str, limn: Spans) -> Spans {
    // One pass over the code and `limn`'s ordered spans: a fence streaming in a chat is lexed
    // again on each beat, so no tag may rescan or shift the spans already kept.
    let mut out = Spans::with_capacity(limn.len());
    let mut limn = limn.into_iter().peekable();
    let mut from = 0;
    while let Some(n) = code[from..].find('<') {
        let open = from + n;
        let name_from = open + if code[open..].starts_with("</") { 2 } else { 1 };
        from = open + 1;
        let starts_non_ascii = code[name_from..]
            .chars()
            .next()
            .is_some_and(|c| !c.is_ascii() && c.is_alphabetic());
        if !starts_non_ascii {
            continue;
        }
        while let Some(span) = limn.next_if(|(range, _)| range.end <= open) {
            out.push(span);
        }
        let quoted = limn.peek().is_some_and(|(range, role)| {
            matches!(role, Role::Comment | Role::String) && range.start <= open
        });
        if quoted {
            continue;
        }
        let tag = tag_spans(code, open, name_from);
        let Some(end) = tag.last().map(|(range, _)| range.end) else {
            continue;
        };
        while limn.next_if(|(range, _)| range.start < end).is_some() {}
        out.extend(tag);
        from = end;
    }
    out.extend(limn);
    out
}

/// One tag's roles from its `<` to its `>` (or the code's end): punctuation, the name as a
/// keyword, attribute names as variables and quoted values as strings.
fn tag_spans(code: &str, open: usize, name_from: usize) -> Spans {
    let tag_name_end = name_end(code, name_from);
    let mut spans: Spans = vec![
        (open..name_from, Role::Punctuation),
        (name_from..tag_name_end, Role::Keyword),
    ];
    let mut at = tag_name_end;
    while let Some(c) = code[at..].chars().next() {
        let (end, role) = match c {
            '>' => (at + 1, Some(Role::Punctuation)),
            '"' | '\'' => {
                let close = code[at + 1..].find(c).map_or(code.len(), |n| at + 2 + n);
                (close, Some(Role::String))
            }
            '/' | '=' => (at + 1, Some(Role::Punctuation)),
            c if c == '_' || c.is_alphabetic() => (name_end(code, at), Some(Role::Variable)),
            c => (at + c.len_utf8(), None),
        };
        if let Some(role) = role {
            spans.push((at..end, role));
        }
        at = end;
        if c == '>' {
            break;
        }
    }
    spans
}

/// The end of an XML name from `from`: letters, digits, `_`, `-`, `.` and `:`.
fn name_end(code: &str, from: usize) -> usize {
    code[from..]
        .char_indices()
        .find(|(_, c)| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ':')))
        .map_or(code.len(), |(n, _)| from + n)
}

/// Tags the app has always read whose grammar `limn` names otherwise.
fn alias(language: &str) -> &str {
    match language {
        // A Justfile's `#` comments, quoted strings, settings and recipe lines read as shell:
        // a Makefile's grammar leaves space-indented recipe lines plain.
        "just" | "justfile" => "bash",
        "xhtml" => "html",
        "shellsession" => "bash",
        other => other,
    }
}

/// Keeps `token` in its role, unless it would cut a character: some grammars match bytes
/// (Erlang's `$é`), and the code between spans is drawn plain anyway.
fn push(out: &mut Spans, code: &str, token: Token) {
    let (start, end) = token.span();
    if start >= end || !code.is_char_boundary(start) || !code.is_char_boundary(end) {
        return;
    }
    let touching = out
        .last()
        .filter(|(last, _)| last.end == start)
        .map(|(_, role)| *role);
    let role = match token.kind {
        // An escape or a marked word (Rust's `TODO`) inside a string, key or comment reads
        // as the text around it, so a comment stays italic and a key stays a key.
        TokenKind::Escape => touching.unwrap_or(Role::String),
        TokenKind::Error => match touching {
            Some(role) => role,
            None => return,
        },
        kind => match role(kind) {
            Some(role) => role,
            None => return,
        },
    };
    if let Some((last, last_role)) = out.last_mut()
        && *last_role == role
        && last.end == start
    {
        last.end = end;
        return;
    }
    out.push((start..end, role));
}

/// Corral's role for a `limn` token kind; plain text keeps the code ink.
fn role(kind: TokenKind) -> Option<Role> {
    Some(match kind {
        TokenKind::Plain | TokenKind::Error => return None,
        TokenKind::Keyword | TokenKind::Constant | TokenKind::Section => Role::Keyword,
        TokenKind::Type => Role::Type,
        TokenKind::Number => Role::Number,
        TokenKind::String | TokenKind::Escape => Role::String,
        TokenKind::Comment => Role::Comment,
        TokenKind::Func => Role::Function,
        TokenKind::Variable | TokenKind::Property => Role::Variable,
        TokenKind::Operator => Role::Operator,
        TokenKind::Punctuation => Role::Punctuation,
        TokenKind::Inserted => Role::Inserted,
        TokenKind::Deleted => Role::Deleted,
    })
}

/// A diff's lines: added and removed lines in their own roles, hunk heads as keywords, file
/// heads as comments.
fn diff(code: &str) -> Spans {
    let mut out = Spans::new();
    let mut at = 0;
    for line in code.split_inclusive('\n') {
        let end = at + line.trim_end_matches('\n').len();
        let role =
            if line.starts_with("+++") || line.starts_with("---") || line.starts_with("diff ") {
                Some(Role::Comment)
            } else if line.starts_with("@@") {
                Some(Role::Keyword)
            } else if line.starts_with('+') {
                Some(Role::Inserted)
            } else if line.starts_with('-') {
                Some(Role::Deleted)
            } else {
                None
            };
        if let Some(role) = role
            && end > at
        {
            out.push((at..end, role));
        }
        at += line.len();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roles(language: &str, code: &str) -> Vec<(&'static str, Role)> {
        let code: &'static str = Box::leak(code.to_owned().into_boxed_str());
        spans(Some(language), code)
            .unwrap()
            .into_iter()
            .map(|(range, role)| (&code[range], role))
            .collect()
    }

    /// An unknown, absent or plain-text language stays plain, so the code reads in the code
    /// ink; so does a grammar `limn` keeps for its own embedding.
    #[test]
    fn an_unknown_language_has_no_roles() {
        assert_eq!(spans(Some("brainfork"), "+[>.<]"), None);
        assert_eq!(spans(None, "fn main() {}"), None);
        assert_eq!(spans(Some("  "), "x"), None);
        assert_eq!(spans(Some("text"), "x = 1"), None);
        assert_eq!(spans(Some("bash-heredoc"), "x"), None);
    }

    /// Spans must cover the common roles without swallowing what follows a string or a
    /// comment, stay on character boundaries for non-ASCII code, and keep the info string's
    /// normalisation (case, attributes after the tag).
    #[test]
    fn rust_roles_cover_keywords_strings_comments_functions_and_types() {
        let found = roles(
            "Rust {.numberLines}",
            "// héllo\nfn main() { let s: String = \"a\\\"é\"; run(42); }",
        );
        for expected in [
            ("// héllo", Role::Comment),
            ("fn", Role::Keyword),
            ("main", Role::Function),
            ("String", Role::Type),
            ("run", Role::Function),
            ("42", Role::Number),
        ] {
            assert!(found.contains(&expected), "{expected:?} in {found:?}");
        }
        assert!(
            found
                .iter()
                .any(|(text, role)| *role == Role::String && text.contains('é')),
            "{found:?}"
        );
    }

    /// Tags only Corral knew (a Justfile, XHTML, a shell session) still get roles.
    #[test]
    fn corral_aliases_keep_their_roles() {
        let just = roles("justfile", "# build it\nbuild:\n    cargo build $FLAGS\n");
        assert!(just.contains(&("# build it", Role::Comment)), "{just:?}");
        assert!(just.contains(&("$FLAGS", Role::Variable)), "{just:?}");
        let xhtml = roles("xhtml", "<p class=\"a\">é</p>");
        assert!(xhtml.iter().any(|(t, _)| *t == "p"), "{xhtml:?}");
        let session = roles("shellsession", "echo \"$HOME\" # note");
        assert!(session.contains(&("# note", Role::Comment)), "{session:?}");
    }

    /// limn's Erlang character literal matches one byte, which cut `é` and panicked the
    /// Markdown view slicing the code at that span.
    #[test]
    fn a_byte_wide_token_never_cuts_a_character() {
        let found = roles("erlang", "X = $é.");
        assert!(
            found
                .iter()
                .all(|(text, _)| !text.contains('$') || text.len() > 1),
            "{found:?}"
        );
    }

    /// limn marks `TODO` in a comment as an error; it must not break the comment's role.
    #[test]
    fn a_marked_word_stays_inside_its_comment() {
        assert_eq!(
            roles("rust", "// TODO: revise"),
            [("// TODO: revise", Role::Comment)]
        );
    }

    /// limn's HTML grammar opens a tag only on an ASCII letter; XHTML's non-ASCII tag names
    /// keep their roles, as before, and ordinary tags around them stay limn's.
    #[test]
    fn xhtml_non_ascii_tags_keep_their_roles() {
        let found = roles("xhtml", "<p><é titre=\"café\"/></p><!-- <ü/> -->");
        for expected in [
            ("p", Role::Keyword),
            ("é", Role::Keyword),
            ("titre", Role::Variable),
            ("\"café\"", Role::String),
        ] {
            assert!(found.contains(&expected), "{expected:?} in {found:?}");
        }
        assert!(!found.contains(&("ü", Role::Keyword)), "{found:?}");
    }

    #[test]
    fn shell_variables_json_keys_and_diff_lines() {
        let sh = roles("sh", "echo \"$HOME\" # note\nls a#b ${X}");
        assert!(sh.contains(&("# note", Role::Comment)), "{sh:?}");
        assert!(!sh.iter().any(|(text, _)| *text == "#b"), "{sh:?}");
        let json = roles("json", "{\"key\": \"value\", \"n\": 1.5}");
        assert!(json.contains(&("\"value\"", Role::String)), "{json:?}");
        assert!(json.contains(&("1.5", Role::Number)), "{json:?}");
        let diff = roles("diff", "@@ -1 +1 @@\n-old\n+new\n");
        assert_eq!(
            diff,
            [
                ("@@ -1 +1 @@", Role::Keyword),
                ("-old", Role::Deleted),
                ("+new", Role::Inserted)
            ]
        );
    }
}
