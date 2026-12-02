//! The app's design tokens: the colours of `theme.json` by role, the fonts in `assets/`, and the
//! text size and row height of each form.

use nsh_core::prelude::*;

use crate::model::appearance::Density;
use crate::model::{Form, Tone};
use crate::state::AppState;

/// A colour role of `theme.json`. Shell roles colour the desktop title bar, the sidebar and the
/// phone health strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Token {
    Bg,
    BgSunk,
    Surface,
    Surface2,
    SurfaceUser,
    Shell,
    ShellInk,
    ShellInk2,
    ShellSel,
    ShellHover,
    /// The hairline between two parts of the shell.
    ShellRule,
    ShellAccent,
    Rule,
    Rule2,
    Ink,
    Ink2,
    Ink3,
    Ink4,
    Sel,
    Hover,
    Focus,
    AccentInk,
    AccentBg,
    Btn,
    BtnInk,
    You,
    YouBg,
    Corral,
    CorralBg,
    Worker,
    WorkerBg,
    Held,
    HeldBg,
    Fail,
    FailBg,
    Ok,
    OkBg,
    /// A diff's added row: its fill, its sign and terminal ink, and its code on the fill.
    DiffAdd,
    DiffAddInk,
    DiffAddText,
    /// A diff's removed row, as `DiffAdd*`.
    DiffDel,
    DiffDelInk,
    DiffDelText,
    /// Marks on the shell, which stays dark under the original theme in both appearances: the
    /// focus ring, the health tones, the needs-you count, and the failing pill with its ink.
    ShellFocus,
    ShellOk,
    ShellHeld,
    ShellYou,
    ShellFail,
    ShellOnFail,
    /// The ring of a control on the shell (the body's focus in the original theme).
    ShellControlFocus,
    /// A diff's changed word: its fill (with the row's ink's alpha) and its underline.
    DiffAddWord,
    DiffDelWord,
    DiffAddMark,
    DiffDelMark,
    /// The fill under an added or removed line of an artifact's or a document's diff preview.
    DiffLineAdd,
    DiffLineDel,
    /// The hue of a band washed in failure (the terminal bar while disconnected), drawn at a
    /// fraction of its strength.
    FailWash,
    /// Written Markdown (`model::reading::MarkdownStyle`): headings, links, quotes and their
    /// rule, list markers, thematic breaks and inline code's ink and fill.
    MdHeading,
    MdLink,
    MdQuote,
    MdQuoteRule,
    MdBullet,
    MdRule,
    MdCodeInk,
    MdCodeBg,
    /// A fenced code block's fill and plain code.
    CodeBg,
    CodeInk,
    /// A fenced code block's syntax roles (`model::reading::syntax`).
    SynComment,
    SynKeyword,
    SynFunction,
    SynVariable,
    SynString,
    SynNumber,
    SynType,
    SynOperator,
    SynPunctuation,
    /// Review cue labels (`model::reading::marks`).
    CueDecision,
    CueWarning,
    CueBlocker,
    CueNextStep,
    /// A personal phrase mark: its fill and the ink on it.
    MarkBg,
    MarkInk,
}

impl Token {
    /// Its key in `theme.json`. The mock's `bg`, `ink`, `btn` and `btn-ink` are shadcn's
    /// `background`, `foreground`, `primary` and `primary-foreground`, so components of `nsh_base`
    /// that read the shadcn names draw in the same colours.
    const fn key(self) -> &'static str {
        match self {
            Token::Bg => "background",
            Token::BgSunk => "bg-sunk",
            Token::Surface => "surface",
            Token::Surface2 => "surface-2",
            Token::SurfaceUser => "surface-user",
            Token::Shell => "shell",
            Token::ShellInk => "shell-ink",
            Token::ShellInk2 => "shell-ink-2",
            Token::ShellSel => "shell-sel",
            Token::ShellHover => "shell-hover",
            Token::ShellRule => "shell-rule",
            Token::ShellAccent => "shell-accent",
            Token::Rule => "rule",
            Token::Rule2 => "rule-2",
            Token::Ink => "foreground",
            Token::Ink2 => "ink-2",
            Token::Ink3 => "ink-3",
            Token::Ink4 => "ink-4",
            Token::Sel => "sel",
            Token::Hover => "hover",
            Token::Focus => "focus",
            Token::AccentInk => "accent-ink",
            Token::AccentBg => "accent-bg",
            Token::Btn => "primary",
            Token::BtnInk => "primary-foreground",
            Token::You => "you",
            Token::YouBg => "you-bg",
            Token::Corral => "corral",
            Token::CorralBg => "corral-bg",
            Token::Worker => "worker",
            Token::WorkerBg => "worker-bg",
            Token::Held => "held",
            Token::HeldBg => "held-bg",
            Token::Fail => "fail",
            Token::FailBg => "fail-bg",
            Token::Ok => "ok",
            Token::OkBg => "ok-bg",
            Token::DiffAdd => "diff-add",
            Token::DiffAddInk => "diff-add-ink",
            Token::DiffAddText => "diff-add-text",
            Token::DiffDel => "diff-del",
            Token::DiffDelInk => "diff-del-ink",
            Token::DiffDelText => "diff-del-text",
            Token::ShellFocus => "shell-focus",
            Token::ShellOk => "shell-ok",
            Token::ShellHeld => "shell-held",
            Token::ShellYou => "shell-you",
            Token::ShellFail => "shell-fail",
            Token::ShellOnFail => "shell-on-fail",
            Token::ShellControlFocus => "shell-control-focus",
            Token::DiffAddWord => "diff-add-word",
            Token::DiffDelWord => "diff-del-word",
            Token::DiffAddMark => "diff-add-mark",
            Token::DiffDelMark => "diff-del-mark",
            Token::DiffLineAdd => "diff-line-add",
            Token::DiffLineDel => "diff-line-del",
            Token::FailWash => "fail-wash",
            Token::MdHeading => "md-heading",
            Token::MdLink => "md-link",
            Token::MdQuote => "md-quote",
            Token::MdQuoteRule => "md-quote-rule",
            Token::MdBullet => "md-bullet",
            Token::MdRule => "md-rule",
            Token::MdCodeInk => "md-code-ink",
            Token::MdCodeBg => "md-code-bg",
            Token::CodeBg => "code-bg",
            Token::CodeInk => "code-ink",
            Token::SynComment => "syn-comment",
            Token::SynKeyword => "syn-keyword",
            Token::SynFunction => "syn-function",
            Token::SynVariable => "syn-variable",
            Token::SynString => "syn-string",
            Token::SynNumber => "syn-number",
            Token::SynType => "syn-type",
            Token::SynOperator => "syn-operator",
            Token::SynPunctuation => "syn-punctuation",
            Token::CueDecision => "cue-decision",
            Token::CueWarning => "cue-warning",
            Token::CueBlocker => "cue-blocker",
            Token::CueNextStep => "cue-next-step",
            Token::MarkBg => "mark-bg",
            Token::MarkInk => "mark-ink",
        }
    }
}

/// The token's colour from the theme (light and dark values, switched natively; a named palette
/// replaces the theme while the app runs, `state::palette`). A token the theme
/// lacks falls back to the theme's foreground, so a typo shows instead of crashing.
pub fn color(token: Token) -> AdaptiveColor {
    let theme = nsh_base::theme();
    theme.color(token.key()).unwrap_or(theme.foreground)
}

/// `build`'s views, built again whenever the tokens change. Views read most colours once, as
/// they are built, and a named palette replaces the tokens while the app runs
/// (`state::palette`), so a shell is drawn again over the new ones; what it shows lives in
/// `AppState` (or, on the phone, its stack kept outside), so the open page and its place stay.
/// The original theme never replaces them, so it is built once.
pub fn redrawn(build: impl Fn() -> AnyElement + 'static) -> AnyElement {
    dynamic(move || {
        let _ = tokens();
        untracked(&build)
    })
    .into_element()
}

pub const FONT_TEXT: &str = asset!("fonts/AtkinsonHyperlegibleNext-Regular.woff2").family;
pub const FONT_MONO: &str = asset!("fonts/AtkinsonHyperlegibleMono-Regular.woff2").family;
/// A pane's screen as read: Cascadia Mono, the product's terminal face (its regular, bold and
/// italic files are in `assets/fonts/`), so the screen looks the same for every owner whatever
/// their own terminal's font; `FONT_MONO` has no box drawing. Its box drawing, blocks, braille and
/// shapes take the letters' advance, so frames line up. A character it lacks falls to the
/// system's monospace: NSH maps `ui-monospace`/`monospace` to each platform's own, and on the web
/// `ui-monospace` is Safari's alone, so named families come before the generic one.
pub const FONT_SCREEN: &str =
    "Cascadia Mono, ui-monospace, Menlo, \"DejaVu Sans Mono\", Consolas, monospace";
const _: () = assert!(
    leads(
        FONT_SCREEN,
        asset!("fonts/CascadiaMono-Regular.woff2").family
    ),
    "FONT_SCREEN must start with the family the shipped Cascadia Mono file names"
);

/// Whether the family list `list` starts with `family`.
const fn leads(list: &str, family: &str) -> bool {
    let (list, family) = (list.as_bytes(), family.as_bytes());
    if list.len() < family.len() {
        return false;
    }
    let mut at = 0;
    while at < family.len() {
        if list[at] != family[at] {
            return false;
        }
        at += 1;
    }
    true
}

/// Text size and row height for the form: Desktop 13 / 30, Phone 16 / 56, Terminal 13 / 16 (points).
pub fn text_size(form: Form) -> f32 {
    match form {
        Form::Desktop | Form::Terminal => 13.0,
        Form::Phone => 16.0,
    }
}

pub fn row_height(form: Form) -> f32 {
    row_height_with(form, Density::Comfortable)
}

/// Row height for `form` and desktop `density`: Phone keeps 56 pt touch rows and Terminal keeps
/// 16 pt Cells regardless of desktop density.
pub fn row_height_with(form: Form, density: Density) -> f32 {
    match form {
        Form::Desktop => match density {
            Density::Comfortable => 30.0,
            Density::Compact => 24.0,
        },
        Form::Phone => 56.0,
        Form::Terminal => 16.0,
    }
}

/// Reactive row height for `app`, tracking `app.density` on Desktop.
pub fn row_height_for(app: AppState) -> f32 {
    match app.form {
        Form::Desktop => row_height_with(Form::Desktop, app.density.get()),
        form => row_height_with(form, Density::Comfortable),
    }
}

/// The widest a desktop page's content reads at, in points (`kit::page::measure`): past it a wide
/// window centres the content instead of stretching it, so a row's facts stay near its title and
/// prose keeps a readable line. Phone and terminal forms take no measure.
///
/// Dashboards and pages of panels or tables (Home, Usage, Timeline).
pub const MEASURE_PAGE: f32 = 1600.0;
/// A record's page (a task, a session's full views); at least 1100 pt plus padding, so the task
/// page's Changes tab still splits its diff side by side.
pub const MEASURE_RECORD: f32 = 1320.0;
/// A feed of one-line rows (Activity › Feed).
pub const MEASURE_FEED: f32 = 1280.0;
/// Forms and settings sections (the mockup's 960).
pub const MEASURE_FORM: f32 = 960.0;
/// A conversation: the transcript and what sits under it (dock, composer, status line).
pub const MEASURE_CONVERSATION: f32 = 820.0;
/// Prose and Markdown: about 75 characters a line.
pub const MEASURE_PROSE: f32 = 680.0;

/// Design-system corner radii (points).
pub const RADIUS_XS: f32 = 4.0;
pub const RADIUS_SM: f32 = 6.0;
pub const RADIUS_MD: f32 = 8.0;
pub const RADIUS_LG: f32 = 12.0;
pub const RADIUS_PHONE: f32 = 10.0;

/// Design-system desktop type scale (points).
pub const TYPE_MICRO: f32 = 11.0;
pub const TYPE_META: f32 = 12.0;
pub const TYPE_BODY: f32 = 13.0;
pub const TYPE_SUBHEAD: f32 = 14.0;
pub const TYPE_TITLE: f32 = 16.0;
pub const TYPE_METRIC: f32 = 22.0;

/// Standard desktop control heights (points).
pub const CONTROL_SM: f32 = 24.0;
pub const CONTROL_MD: f32 = 30.0;

/// Always-dark colour (the dark appearance's shell) for modal backdrops and drop shadows,
/// even when Light mode draws a light shell.
pub fn scrim() -> AdaptiveColor {
    let dark = color(Token::Shell).dark;
    AdaptiveColor { light: dark, dark }
}

/// The colour a health tone is drawn in.
pub fn tone(tone: Tone) -> AdaptiveColor {
    color(match tone {
        Tone::Ok => Token::Ok,
        Tone::Warn => Token::Held,
        Tone::Fail => Token::Fail,
        Tone::Muted => Token::Ink3,
    })
}

#[cfg(test)]
#[path = "tokens_tests.rs"]
mod tests;
