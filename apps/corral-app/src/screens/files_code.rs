//! Syntax highlighting, language badges, source viewer, and semantic icon colors for Insight ›
//! Files and the shared file preview. Uses Corral's pinned `limn` syntax lexer
//! (`model::reading::syntax`) and maps spans onto the active palette's `Token::Syn*` roles.

use nsh_core::prelude::*;

use crate::model::Form;
use crate::model::files::preview::Line;
use crate::model::reading::syntax::{self, Role};
use crate::state::AppState;
use crate::ui::term;
use crate::ui::tokens::{FONT_MONO, FONT_TEXT, Token, color};

/// Control characters other than tabs never reach the screen.
pub fn display_line(line: &str) -> String {
    line.chars()
        .map(|c| match c {
            '\t' => "    ".to_owned(),
            c if c.is_control() => '\u{fffd}'.to_string(),
            c => c.to_string(),
        })
        .collect()
}

fn extension_lower(name: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    match base {
        "Cargo.lock" => "toml".to_owned(),
        "Makefile" | "makefile" | "GNUmakefile" => "makefile".to_owned(),
        "Dockerfile" | "Containerfile" => "dockerfile".to_owned(),
        "Justfile" | "justfile" => "just".to_owned(),
        _ => base
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .unwrap_or_default(),
    }
}

/// Syntax grammar name accepted by `model::reading::syntax::spans` for file `name`.
pub fn language_for(name: &str) -> Option<&'static str> {
    Some(match extension_lower(name).as_str() {
        "rs" => "rust",
        "ts" => "ts",
        "tsx" => "tsx",
        "js" | "mjs" | "cjs" => "js",
        "jsx" => "jsx",
        "py" => "python",
        "md" | "markdown" | "mdx" => "markdown",
        "toml" => "toml",
        "json" | "jsonc" => "json",
        "yaml" | "yml" => "yaml",
        "sh" | "bash" | "zsh" => "bash",
        "css" | "scss" => "css",
        "html" | "htm" | "xhtml" => "html",
        "sql" => "sql",
        "go" => "go",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" => "cpp",
        "diff" | "patch" => "diff",
        "makefile" => "makefile",
        "dockerfile" => "dockerfile",
        "just" => "just",
        _ => return None,
    })
}

/// Human-readable language chip label for a file's review header.
pub fn language_label(name: &str) -> Option<&'static str> {
    Some(match extension_lower(name).as_str() {
        "rs" => "Rust",
        "ts" => "TypeScript",
        "tsx" => "TSX",
        "js" | "mjs" | "cjs" => "JavaScript",
        "jsx" => "JSX",
        "py" => "Python",
        "md" | "markdown" | "mdx" => "Markdown",
        "toml" => "TOML",
        "json" | "jsonc" => "JSON",
        "yaml" | "yml" => "YAML",
        "sh" | "bash" | "zsh" => "Shell",
        "css" | "scss" => "CSS",
        "html" | "htm" | "xhtml" => "HTML",
        "sql" => "SQL",
        "go" => "Go",
        "c" | "h" => "C",
        "cc" | "cpp" | "cxx" | "hpp" => "C++",
        "diff" | "patch" => "Diff",
        "makefile" => "Makefile",
        "dockerfile" => "Dockerfile",
        "just" => "Justfile",
        _ => return None,
    })
}

/// Whether `name` is a Markdown file that supports a Preview / Source toggle.
pub fn is_markdown(name: &str) -> bool {
    matches!(extension_lower(name).as_str(), "md" | "markdown" | "mdx")
}

/// Semantic icon tint token for file tree glyphs.
pub fn icon_token(name: &str) -> Token {
    match extension_lower(name).as_str() {
        "rs" => Token::SynKeyword,
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" => Token::SynFunction,
        "md" | "markdown" | "mdx" | "txt" => Token::SynString,
        "toml" | "json" | "jsonc" | "yaml" | "yml" => Token::SynNumber,
        "sh" | "bash" | "zsh" | "py" | "go" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" => {
            Token::SynType
        }
        "css" | "scss" | "html" | "htm" | "xhtml" | "sql" => Token::SynVariable,
        "diff" | "patch" => Token::DiffAddInk,
        _ => Token::Ink3,
    }
}

/// Palette color token for a syntax token role.
pub fn role_token(role: Role) -> Token {
    match role {
        Role::Comment => Token::SynComment,
        Role::Keyword => Token::SynKeyword,
        Role::Function => Token::SynFunction,
        Role::Variable => Token::SynVariable,
        Role::String => Token::SynString,
        Role::Number => Token::SynNumber,
        Role::Type => Token::SynType,
        Role::Operator => Token::SynOperator,
        Role::Punctuation => Token::SynPunctuation,
        Role::Inserted => Token::DiffAddInk,
        Role::Deleted => Token::DiffDelInk,
    }
}

/// Highlights `lines` in one whole-snippet pass so multi-line constructs stay colored, then
/// splits the highlighted spans cleanly per displayed line.
pub fn highlight_lines(name: &str, lines: &[Line]) -> Vec<Vec<(String, Option<Role>)>> {
    let displayed: Vec<String> = lines.iter().map(|line| display_line(&line.text)).collect();
    let Some(lang) = language_for(name) else {
        return displayed
            .into_iter()
            .map(|text| vec![(text, None)])
            .collect();
    };
    let joined = displayed.join("\n");
    let Some(spans) = syntax::spans(Some(lang), &joined) else {
        return displayed
            .into_iter()
            .map(|text| vec![(text, None)])
            .collect();
    };

    let mut out = Vec::with_capacity(displayed.len());
    let mut line_start = 0;
    let mut span_idx = 0;

    for text in &displayed {
        let line_end = line_start + text.len();
        let mut segments = Vec::new();
        let mut cursor = line_start;

        while span_idx < spans.len() && spans[span_idx].0.end <= line_start {
            span_idx += 1;
        }
        let mut probe = span_idx;
        while probe < spans.len() && spans[probe].0.start < line_end {
            let (ref range, role) = spans[probe];
            let s = range.start.max(cursor).min(line_end);
            let e = range.end.min(line_end);
            if s > cursor {
                segments.push((joined[cursor..s].to_owned(), None));
            }
            if e > s {
                segments.push((joined[s..e].to_owned(), Some(role)));
                cursor = e;
            }
            if range.end <= line_end {
                probe += 1;
                span_idx = probe;
            } else {
                break;
            }
        }
        if cursor < line_end || segments.is_empty() {
            segments.push((joined[cursor..line_end].to_owned(), None));
        }
        out.push(segments);
        line_start = line_end + 1;
    }

    out
}

/// Renders file lines with tabular line numbers, syntax highlighting, and target line marks.
pub fn source(app: AppState, file_name: &str, lines: &[Line]) -> AnyElement {
    let form = app.form;
    let digits = lines.last().map_or(1, |line| line.number.to_string().len());
    if form == Form::Terminal {
        let rows: Vec<AnyElement> = lines
            .iter()
            .map(|line| {
                let number = text(format!("{:>digits$}", line.number))
                    .font_family(FONT_MONO)
                    .text_color(color(if line.marked { Token::Ink } else { Token::Ink4 }));
                let words = text(display_line(&line.text))
                    .font_family(FONT_MONO)
                    .text_color(color(Token::Ink))
                    .flex_shrink_0();
                let row = view()
                    .test_id(&format!("file-line-{}", line.number))
                    .flex_row()
                    .gap(term::cells(1.0))
                    .child(number.flex_none())
                    .child(words);
                if line.marked {
                    row.bg(color(Token::Sel)).into_element()
                } else {
                    row.into_element()
                }
            })
            .collect();
        let block = view()
            .test_id("file-source")
            .selectable(true)
            .flex_col()
            .flex_shrink_0()
            .children(rows);
        return crate::ui::composer::terminal_selectable(app, view().selectable(true))
            .child(block)
            .into_element();
    }

    let highlighted = highlight_lines(file_name, lines);
    let gutter_w = ((digits.max(2) as f32) * 8.0 + 18.0).max(36.0);
    let rows: Vec<AnyElement> = lines
        .iter()
        .zip(highlighted)
        .map(|(line, spans)| {
            let number = view()
                .w(px(gutter_w))
                .flex_none()
                .px(px(8.0))
                .py(px(if form == Form::Phone { 2.0 } else { 1.5 }))
                .bg(color(if line.marked {
                    Token::Sel
                } else {
                    Token::BgSunk
                }))
                .border_r_1()
                .border_color(color(Token::Rule))
                .items_end()
                .child(
                    text(format!("{:>digits$}", line.number))
                        .font_family(FONT_MONO)
                        .tabular_nums()
                        .text_size(px(11.5))
                        .line_height(px(19.0))
                        .text_color(color(if line.marked {
                            Token::AccentInk
                        } else {
                            Token::Ink4
                        }))
                        .font_weight(if line.marked {
                            FontWeight::BOLD
                        } else {
                            FontWeight::NORMAL
                        }),
                );
            let mut pieces = Vec::with_capacity(spans.len());
            for (chunk, role) in spans {
                let piece = text(chunk);
                let piece = match role {
                    Some(role) => piece
                        .text_color(color(role_token(role)))
                        .when(role == Role::Comment, |t| t.italic()),
                    None => piece.text_color(color(Token::Ink)),
                };
                pieces.push(piece.into_element());
            }
            let code_cell = view()
                .flex_1()
                .min_w(px(0.0))
                .px(px(12.0))
                .py(px(if form == Form::Phone { 2.0 } else { 1.5 }))
                .child(
                    text("")
                        .font_family(FONT_MONO)
                        .text_size(px(if form == Form::Phone { 13.0 } else { 12.5 }))
                        .line_height(px(19.0))
                        .text_color(color(Token::Ink))
                        .flex_shrink_0()
                        .children(pieces),
                );
            view()
                .test_id(&format!("file-line-{}", line.number))
                .flex_row()
                .items_stretch()
                .when(line.marked, |r| r.bg(color(Token::Sel)))
                .child(number)
                .child(code_cell)
                .into_element()
        })
        .collect();
    let block = view()
        .test_id("file-source")
        .selectable(true)
        .flex_col()
        .flex_shrink_0()
        .children(rows);
    view()
        .border_1()
        .border_color(color(Token::Rule))
        .bg(color(Token::Surface))
        .rounded(px(8.0))
        .overflow_hidden()
        .child(scroll().horizontal().child(block))
        .into_element()
}

/// Segmented Preview | Source switcher for Markdown files on graphical forms.
pub fn markdown_mode_toggle(rendered_md: Signal<bool>) -> AnyElement {
    dynamic(move || {
        let is_rendered = rendered_md.get();
        untracked(|| {
            let tab = |title: &'static str,
                       id: &'static str,
                       hint: &'static str,
                       active: bool,
                       target_mode: bool| {
                view()
                    .test_id(id)
                    .accessible(true)
                    .role(AccessibilityRole::Button)
                    .label(hint)
                    .accessibility_state(AccessibilityState {
                        selected: active,
                        ..AccessibilityState::default()
                    })
                    .cursor_pointer()
                    .px(px(9.0))
                    .py(px(3.0))
                    .rounded(px(4.0))
                    .when(active, |v| v.bg(color(Token::Surface)))
                    .when(!active, |v| v.hover(|s| s.bg(color(Token::Surface2))))
                    .focus_visible(|s| {
                        s.outline(px(1.5))
                            .outline_color(color(Token::Focus))
                            .outline_offset(px(-1.0))
                    })
                    .on_press(move || rendered_md.set(target_mode))
                    .child(
                        text(title)
                            .font_family(FONT_TEXT)
                            .text_size(px(12.0))
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if active {
                                color(Token::Ink)
                            } else {
                                color(Token::Ink2)
                            })
                            .number_of_lines(1u32),
                    )
                    .into_element()
            };
            view()
                .flex_none()
                .flex_row()
                .items_center()
                .gap(px(2.0))
                .p(px(2.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(color(Token::Rule))
                .bg(color(Token::BgSunk))
                .child(tab(
                    "Preview",
                    "btn-file-mode-preview",
                    "Preview formatted Markdown",
                    is_rendered,
                    true,
                ))
                .child(tab(
                    "Source",
                    "btn-file-mode-source",
                    "View raw Markdown source",
                    !is_rendered,
                    false,
                ))
                .into_element()
        })
    })
    .into_element()
}
