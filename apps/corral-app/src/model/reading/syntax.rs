//! Syntax roles of a language-tagged code fence: a small lexer per family of languages that
//! finds comments, strings, numbers, keywords, function and type names, variables, operators
//! and punctuation, each drawn in the palette's `syntax_*` role. A language it does not know
//! (or no language) is `None`, and its code stays plain and readable in the code ink.
//!
//! Pure and linear in the code's length, so a fence streaming in a chat is lexed again on each
//! beat without a cache. The code itself is never changed: roles are byte ranges over it.

use std::ops::Range;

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

/// The roles of `code` in `language`, or `None` for a language without a lexer here.
pub fn spans(language: Option<&str>, code: &str) -> Option<Spans> {
    let language = language?.trim().to_ascii_lowercase();
    let language = language.split([' ', '{', ',']).next().unwrap_or_default();
    if matches!(language, "diff" | "patch") {
        return Some(diff(code));
    }
    let lang = lang(language)?;
    Some(Lexer::new(code, lang).run())
}

/// How one family of languages is lexed.
struct Lang {
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    quotes: &'static [char],
    keywords: &'static [&'static str],
    /// Keywords match whatever their case (SQL).
    any_case: bool,
    /// A capitalised name is a type (Rust, Go, Java, TypeScript, ...).
    capital_types: bool,
    /// `$name` and `${name}` are variables (shells).
    dollar_vars: bool,
    /// `key:` or `key =` at a line's start is a variable (YAML, TOML), and a string followed
    /// by `:` is a key (JSON).
    keys: bool,
    /// `<tag attr="…">` markup.
    markup: bool,
}

const fn lang_base() -> Lang {
    Lang {
        line_comments: &[],
        block_comment: None,
        quotes: &['"', '\''],
        keywords: &[],
        any_case: false,
        capital_types: false,
        dollar_vars: false,
        keys: false,
        markup: false,
    }
}

const RUST: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern",
    "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub",
    "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true", "type",
    "unsafe", "use", "where", "while", "yield",
];
const JS: &[&str] = &[
    "abstract",
    "as",
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "declare",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "from",
    "function",
    "get",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "keyof",
    "let",
    "namespace",
    "new",
    "null",
    "of",
    "private",
    "protected",
    "public",
    "readonly",
    "return",
    "set",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "type",
    "typeof",
    "undefined",
    "var",
    "void",
    "while",
    "with",
    "yield",
];
const PYTHON: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif",
    "else", "except", "False", "finally", "for", "from", "global", "if", "import", "in", "is",
    "lambda", "match", "case", "None", "nonlocal", "not", "or", "pass", "raise", "return", "True",
    "try", "while", "with", "yield", "self",
];
const SHELL: &[&str] = &[
    "case", "do", "done", "elif", "else", "esac", "export", "fi", "for", "function", "if", "in",
    "local", "readonly", "return", "set", "shift", "then", "unset", "until", "while",
];
const C_LIKE: &[&str] = &[
    "abstract",
    "auto",
    "bool",
    "break",
    "case",
    "catch",
    "char",
    "chan",
    "class",
    "const",
    "continue",
    "default",
    "defer",
    "delete",
    "do",
    "double",
    "else",
    "enum",
    "extends",
    "extern",
    "false",
    "final",
    "float",
    "for",
    "fun",
    "func",
    "go",
    "goto",
    "if",
    "implements",
    "import",
    "inline",
    "int",
    "interface",
    "let",
    "long",
    "map",
    "namespace",
    "new",
    "nil",
    "null",
    "object",
    "override",
    "package",
    "private",
    "protected",
    "public",
    "range",
    "return",
    "select",
    "short",
    "signed",
    "sizeof",
    "static",
    "struct",
    "super",
    "switch",
    "template",
    "this",
    "throw",
    "throws",
    "true",
    "try",
    "type",
    "typedef",
    "union",
    "unsigned",
    "using",
    "val",
    "var",
    "virtual",
    "void",
    "volatile",
    "when",
    "while",
];
const RUBY: &[&str] = &[
    "begin", "class", "def", "do", "else", "elsif", "end", "ensure", "false", "for", "if",
    "module", "next", "nil", "require", "rescue", "return", "self", "then", "true", "unless",
    "until", "when", "while", "yield",
];
const SQL: &[&str] = &[
    "add",
    "all",
    "alter",
    "and",
    "as",
    "asc",
    "begin",
    "by",
    "case",
    "commit",
    "create",
    "delete",
    "desc",
    "distinct",
    "drop",
    "else",
    "end",
    "exists",
    "from",
    "group",
    "having",
    "in",
    "index",
    "inner",
    "insert",
    "into",
    "is",
    "join",
    "key",
    "left",
    "limit",
    "not",
    "null",
    "on",
    "or",
    "order",
    "outer",
    "primary",
    "references",
    "right",
    "select",
    "set",
    "table",
    "then",
    "union",
    "update",
    "values",
    "when",
    "where",
    "with",
];
const DATA: &[&str] = &["true", "false", "null", "yes", "no", "on", "off"];

fn lang(language: &str) -> Option<Lang> {
    let c_comments = (&["//"][..], Some(("/*", "*/")));
    Some(match language {
        "rust" | "rs" => Lang {
            line_comments: c_comments.0,
            block_comment: c_comments.1,
            quotes: &['"'],
            keywords: RUST,
            capital_types: true,
            ..lang_base()
        },
        "js" | "javascript" | "jsx" | "mjs" | "cjs" | "ts" | "typescript" | "tsx" | "mts" => Lang {
            line_comments: c_comments.0,
            block_comment: c_comments.1,
            quotes: &['"', '\'', '`'],
            keywords: JS,
            capital_types: true,
            ..lang_base()
        },
        "python" | "py" => Lang {
            line_comments: &["#"],
            keywords: PYTHON,
            capital_types: true,
            ..lang_base()
        },
        "sh" | "bash" | "shell" | "zsh" | "fish" | "console" | "shellsession" => Lang {
            line_comments: &["#"],
            keywords: SHELL,
            dollar_vars: true,
            ..lang_base()
        },
        "c" | "h" | "cpp" | "c++" | "cc" | "hpp" | "cxx" | "go" | "golang" | "java" | "kotlin"
        | "kt" | "kts" | "swift" | "cs" | "csharp" | "c#" | "scala" | "dart" | "zig" | "proto"
        | "protobuf" => Lang {
            line_comments: c_comments.0,
            block_comment: c_comments.1,
            keywords: C_LIKE,
            capital_types: true,
            ..lang_base()
        },
        "ruby" | "rb" => Lang {
            line_comments: &["#"],
            keywords: RUBY,
            capital_types: true,
            ..lang_base()
        },
        "sql" | "sqlite" | "postgresql" | "postgres" | "mysql" => Lang {
            line_comments: &["--"],
            block_comment: Some(("/*", "*/")),
            keywords: SQL,
            any_case: true,
            ..lang_base()
        },
        "json" | "jsonc" | "json5" | "jsonl" | "ndjson" => Lang {
            line_comments: c_comments.0,
            block_comment: c_comments.1,
            quotes: &['"'],
            keywords: DATA,
            keys: true,
            ..lang_base()
        },
        "toml" | "ini" | "cfg" | "conf" | "yaml" | "yml" | "dotenv" | "env" | "properties" => {
            Lang {
                line_comments: &["#"],
                keywords: DATA,
                keys: true,
                ..lang_base()
            }
        }
        "css" | "scss" | "less" => Lang {
            line_comments: &[],
            block_comment: c_comments.1,
            ..lang_base()
        },
        "html" | "xml" | "svg" | "xhtml" | "vue" | "svelte" | "plist" => Lang {
            block_comment: Some(("<!--", "-->")),
            quotes: &['"', '\''],
            markup: true,
            ..lang_base()
        },
        "lua" => Lang {
            line_comments: &["--"],
            keywords: &[
                "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "if",
                "in", "local", "nil", "not", "or", "repeat", "return", "then", "true", "until",
                "while",
            ],
            ..lang_base()
        },
        "dockerfile" | "docker" | "makefile" | "make" | "just" | "justfile" => Lang {
            line_comments: &["#"],
            dollar_vars: true,
            ..lang_base()
        },
        _ => return None,
    })
}

const OPERATORS: &str = "+-*/%=<>!&|^~?:@";
const PUNCTUATION: &str = "(){}[];,.";

struct Lexer<'a> {
    code: &'a str,
    lang: Lang,
    at: usize,
    out: Spans,
    /// Whether only white space has come since the line started.
    line_start: bool,
}

impl<'a> Lexer<'a> {
    fn new(code: &'a str, lang: Lang) -> Self {
        Self {
            code,
            lang,
            at: 0,
            out: Spans::new(),
            line_start: true,
        }
    }

    fn rest(&self) -> &'a str {
        &self.code[self.at..]
    }

    fn push(&mut self, end: usize, role: Role) {
        let start = self.at;
        self.at = end;
        if start == end {
            return;
        }
        if let Some((last, last_role)) = self.out.last_mut()
            && *last_role == role
            && last.end == start
        {
            last.end = end;
            return;
        }
        self.out.push((start..end, role));
    }

    /// The end of the line from `from`, its line break excluded.
    fn line_end(&self, from: usize) -> usize {
        self.code[from..]
            .find('\n')
            .map_or(self.code.len(), |n| from + n)
    }

    fn run(mut self) -> Spans {
        while let Some(c) = self.rest().chars().next() {
            let starts_line = self.line_start;
            if c == '\n' {
                self.line_start = true;
                self.at += 1;
                continue;
            }
            if c.is_whitespace() {
                self.at += c.len_utf8();
                continue;
            }
            self.line_start = false;
            if self.comment() || self.string(c) || self.markup(c) {
                continue;
            }
            if c.is_ascii_digit() {
                let end = self.word_end(self.at);
                self.push(end, Role::Number);
            } else if self.lang.dollar_vars && c == '$' {
                self.variable();
            } else if c == '_' || c.is_alphabetic() {
                self.word(starts_line);
            } else if OPERATORS.contains(c) {
                self.push(self.at + c.len_utf8(), Role::Operator);
            } else if PUNCTUATION.contains(c) {
                self.push(self.at + c.len_utf8(), Role::Punctuation);
            } else {
                self.at += c.len_utf8();
            }
        }
        self.out
    }

    fn comment(&mut self) -> bool {
        let rest = self.rest();
        // A shell's `#` starts a comment only where a word could start.
        let word_before = self.code[..self.at]
            .chars()
            .next_back()
            .is_some_and(|c| !c.is_whitespace());
        if let Some(_marker) = self
            .lang
            .line_comments
            .iter()
            .find(|marker| rest.starts_with(**marker))
            .filter(|marker| **marker != "#" || !word_before)
        {
            let end = self.line_end(self.at);
            self.push(end, Role::Comment);
            return true;
        }
        if let Some((open, close)) = self.lang.block_comment
            && rest.starts_with(open)
        {
            let end = rest[open.len()..]
                .find(close)
                .map_or(self.code.len(), |n| self.at + open.len() + n + close.len());
            self.push(end, Role::Comment);
            return true;
        }
        false
    }

    fn string(&mut self, quote: char) -> bool {
        if !self.lang.quotes.contains(&quote) {
            return false;
        }
        let rest = self.rest();
        let triple: String = std::iter::repeat_n(quote, 3).collect();
        let end = if rest.starts_with(&triple) {
            rest[3..]
                .find(&triple)
                .map_or(self.code.len(), |n| self.at + 3 + n + 3)
        } else {
            let mut escaped = false;
            let mut end = None;
            for (n, c) in rest.char_indices().skip(1) {
                if c == '\n' && quote != '`' {
                    break;
                }
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == quote {
                    end = Some(self.at + n + c.len_utf8());
                    break;
                }
            }
            match end {
                Some(end) => end,
                // An unclosed quote (an apostrophe, a lifetime) is only itself.
                None if quote == '\'' => {
                    self.push(self.at + 1, Role::Punctuation);
                    return true;
                }
                None => self.line_end(self.at),
            }
        };
        let key = self.lang.keys
            && self.code[end..]
                .trim_start_matches([' ', '\t'])
                .starts_with(':');
        self.push(end, if key { Role::Variable } else { Role::String });
        true
    }

    /// A tag's name and attributes: `<name`, `</name`, `attr=`.
    fn markup(&mut self, c: char) -> bool {
        if !self.lang.markup || c != '<' {
            return false;
        }
        let name_from = self.at + if self.rest().starts_with("</") { 2 } else { 1 };
        let name_end = self.word_end(name_from);
        if name_end == name_from {
            return false;
        }
        self.push(name_from, Role::Punctuation);
        self.push(name_end, Role::Keyword);
        // Attributes up to the tag's end.
        while let Some(c) = self.rest().chars().next() {
            match c {
                '>' => {
                    self.push(self.at + 1, Role::Punctuation);
                    break;
                }
                '"' | '\'' => {
                    self.string(c);
                }
                '/' | '=' => self.push(self.at + 1, Role::Punctuation),
                c if c == '_' || c.is_alphabetic() => {
                    let end = self.word_end(self.at);
                    self.push(end, Role::Variable);
                }
                c => self.at += c.len_utf8(),
            }
        }
        true
    }

    /// The end of the word from `from`: letters, digits, `_`, `-` (inside), `.` after a digit.
    fn word_end(&self, from: usize) -> usize {
        let mut end = from;
        for (n, c) in self.code[from..].char_indices() {
            let digit_dot = c == '.'
                && self.code[from..from + n]
                    .chars()
                    .all(|c| c.is_ascii_digit() || c == '_');
            let dash = c == '-' && (self.lang.markup || self.lang.keys) && n > 0;
            if c.is_alphanumeric() || c == '_' || digit_dot || dash {
                end = from + n + c.len_utf8();
            } else {
                break;
            }
        }
        end
    }

    fn variable(&mut self) {
        let rest = self.rest();
        let end = if rest.starts_with("${") {
            rest.find('}')
                .map_or(self.line_end(self.at), |n| self.at + n + 1)
        } else {
            let from = self.at + 1;
            let end = self.word_end(from);
            if end == from {
                // `$?`, `$1`, `$@`: one character.
                rest[1..]
                    .chars()
                    .next()
                    .map_or(from, |c| from + c.len_utf8())
            } else {
                end
            }
        };
        self.push(end, Role::Variable);
    }

    fn word(&mut self, starts_line: bool) {
        let end = self.word_end(self.at);
        let word = &self.code[self.at..end];
        let after = self.code[end..].trim_start_matches([' ', '\t']);
        let keyword = if self.lang.any_case {
            self.lang
                .keywords
                .iter()
                .any(|k| k.eq_ignore_ascii_case(word))
        } else {
            self.lang.keywords.contains(&word)
        };
        let role = if self.lang.keys
            && starts_line
            && (after.starts_with(':') || after.starts_with('='))
        {
            Some(Role::Variable)
        } else if keyword {
            Some(Role::Keyword)
        } else if after.starts_with('(') || after.starts_with("!(") || after.starts_with("![") {
            Some(Role::Function)
        } else if self.lang.capital_types && word.starts_with(|c: char| c.is_uppercase()) {
            Some(Role::Type)
        } else {
            None
        };
        match role {
            Some(role) => self.push(end, role),
            None => self.at = end,
        }
    }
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

    /// An unknown or absent language stays plain, so the code reads in the code ink.
    #[test]
    fn an_unknown_language_has_no_roles() {
        assert_eq!(spans(Some("brainfork"), "+[>.<]"), None);
        assert_eq!(spans(None, "fn main() {}"), None);
        assert_eq!(spans(Some("  "), "x"), None);
    }

    /// A lexer must cover the common roles without swallowing what follows a string or a
    /// comment, and its ranges must stay on character boundaries for non-ASCII code.
    #[test]
    fn rust_roles_cover_keywords_strings_comments_functions_and_types() {
        let found = roles(
            "rust",
            "// héllo\nfn main() { let s: String = \"a\\\"é\"; run(42); }",
        );
        for expected in [
            ("// héllo", Role::Comment),
            ("fn", Role::Keyword),
            ("main", Role::Function),
            ("String", Role::Type),
            ("\"a\\\"é\"", Role::String),
            ("run", Role::Function),
            ("42", Role::Number),
        ] {
            assert!(found.contains(&expected), "{expected:?} in {found:?}");
        }
    }

    #[test]
    fn shell_variables_comments_and_json_keys() {
        let sh = roles("sh", "echo \"$HOME\" # note\nls a#b ${X}");
        assert!(sh.contains(&("# note", Role::Comment)), "{sh:?}");
        assert!(sh.contains(&("${X}", Role::Variable)), "{sh:?}");
        assert!(!sh.iter().any(|(text, _)| *text == "#b"), "{sh:?}");
        let json = roles("json", "{\"key\": \"value\", \"n\": 1.5}");
        assert!(json.contains(&("\"key\"", Role::Variable)), "{json:?}");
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
