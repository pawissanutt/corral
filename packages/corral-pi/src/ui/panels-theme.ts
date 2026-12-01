import type { MarkdownTransformer, Theme, ThemeBg, ThemeColor } from "@earendil-works/pi-coding-agent";
import { DRACULA_BG, DRACULA_FG, type ThemeClass } from "./dracula.ts";
import { activePalette, ansi, type Appearance, type PanelPalette } from "./appearance.ts";
import { keyLabel, piKey } from "./keymap.ts";
import { PANEL_MUTED, PANEL_TEXT } from "./panels-view.ts";
import { currentReading, highlightingFence, inlineCodePair, markdownInks } from "./reading-theme.ts";

/** Markdown that opens with block syntax keeps it: the label then stands on its own line. */
const BLOCK_START = /^\s*(#|>|[-*+]\s|\d+[.)]\s|```|~~~|\|)/;
/**
 * The owner's messages in the session transcript open with `you` in muted, as the mock's user bubble does.
 * Registered for user Markdown only; a view that labels a user-style message itself filters this one out.
 */
export const userLabel: MarkdownTransformer = (markdown, context) => context.messageType !== "user" ? markdown
  : `${PANEL_MUTED}you${PANEL_TEXT}${BLOCK_START.test(markdown) ? "\n\n" : " "}${markdown}`;

/**
 * Thinking opens with a bold `thinking` lead; the text itself is muted (`thinkingText`), so the agent's reasoning
 * never reads as its answer. Applies to the `assistant-thinking` surface only.
 */
export const thinkingLead: MarkdownTransformer = (markdown, context) => context.messageType !== "assistant-thinking" ? markdown
  : `\x1b[1mthinking\x1b[22m${BLOCK_START.test(markdown) ? "\n\n" : " "}${markdown}`;

/** The row Pi draws in place of hidden thinking, naming the key that shows it. */
export function hiddenThinkingLabel(): string {
  const key = piKey("app.thinking.toggle");
  return key ? `thinking hidden · ${keyLabel(key)} shows it` : "thinking hidden";
}

/** Syntax tokens: coloured in Markdown fences only; an empty ink leaves the fence's `mdCodeBlock` colour around them. */
const SYNTAX: ReadonlySet<string> = new Set(["syntaxComment", "syntaxKeyword", "syntaxFunction", "syntaxVariable", "syntaxString",
  "syntaxNumber", "syntaxType", "syntaxOperator", "syntaxPunctuation"]);
const DIFF: ReadonlySet<string> = new Set(["toolDiffAdded", "toolDiffRemoved"]);

const BOLD = ["\x1b[1m", "\x1b[22m"] as const, UNDERLINE = ["\x1b[4m", "\x1b[24m"] as const;
/** Non-colour cues for tokens that otherwise read as body text under the terminal's default colours. */
const REDUCED_CUES: Partial<Record<ThemeColor, readonly [string, string]>> = {
  mdHeading: BOLD, toolTitle: BOLD, mdLink: UNDERLINE,
};

/**
 * The terminal's light or dark appearance as Pi knows it: the background it reported, else its colour-scheme report,
 * else `COLORFGBG`, else dark. A theme with no colours of its own answers with exactly that.
 */
export function terminalThemeAppearance(ThemeCtor: ThemeClass, mode: ReturnType<Theme["getColorMode"]>): "light" | "dark" {
  const blank = (keys: readonly string[]) => Object.fromEntries(keys.map(key => [key, ""]));
  return new ThemeCtor(blank(Object.keys(DRACULA_FG)) as typeof DRACULA_FG, blank(Object.keys(DRACULA_BG)) as typeof DRACULA_BG, mode).appearance;
}

/**
 * Packaged host theme only: ambient theme discovery remains disabled. Every surface Pi paints is the one
 * canvas background (assistant text, tool cards, custom messages) except the user message bubble and the
 * selection and search highlights. Without truecolor every token is the terminal default (`""`): Pi keeps its
 * own non-colour cues (bold headings, underlined links and search hits, `+`/`-` diff lines, selection markers).
 */
export function panelTheme(ThemeCtor: ThemeClass, mode: ReturnType<Theme["getColorMode"]>, appearance: Appearance | PanelPalette = "dark"): Theme {
  const p = typeof appearance === "string" ? activePalette(appearance) : appearance;
  const name = `corral-${p.id.replace(/^corral-/, "")}`;
  if (p.ink !== "catalog") {
    const blank = (keys: readonly string[]) => Object.fromEntries(keys.map(key => [key, ""]));
    // Colour cannot set these apart here: headings and tool titles read bold, links underlined, secondary text faint.
    class ReducedTheme extends ThemeCtor {
      override fg(color: ThemeColor, text: string): string {
        const cue = REDUCED_CUES[color];
        return cue ? `${cue[0]}${super.fg(color, text)}${cue[1]}` : super.fg(color, text);
      }
      // Pi draws search hits and the current match with these; raw SGR keeps them visible even where Chalk is off.
      override bold(text: string): string { return `${BOLD[0]}${text}${BOLD[1]}`; }
      override underline(text: string): string { return `${UNDERLINE[0]}${text}${UNDERLINE[1]}`; }
      override inverse(text: string): string { return `\x1b[7m${text}\x1b[27m`; }
    }
    return new ReducedTheme(blank(Object.keys(DRACULA_FG)) as typeof DRACULA_FG, blank(Object.keys(DRACULA_BG)) as typeof DRACULA_BG,
      mode, { name, appearance: p.appearance, dim: ["muted", "dim", "thinkingText"] });
  }
  // Set all syntax/markdown tokens too: dark-theme inherited colors are unreadable on light panels.
  const fg = Object.fromEntries(Object.keys(DRACULA_FG).map(key => [key, p.text])) as typeof DRACULA_FG;
  const bg = Object.fromEntries(Object.keys(DRACULA_BG).map(key => [key, p.background])) as typeof DRACULA_BG;
  // Syntax inks paint Markdown fences only (Colorful): elsewhere, such as a tool row's highlighted file, a syntax token
  // draws no colour of its own and reads as plain text, so tool output stays apart from prose.
  // Inline code whose ink alone is not readable everywhere reads as the catalog's inline-code pair (ink on its fill).
  const codeFill = inlineCodePair(p)?.fill;
  const codeOpen = codeFill ? ansi(codeFill, true) : "";
  // A fill closed inside the user bubble (inline code) re-opens the bubble's own fill for the rest of the row.
  const bubbleOpen = ansi(p.bubble, true);
  class PanelTheme extends ThemeCtor {
    override fg(color: ThemeColor, text: string): string {
      if (color === "mdCode" && codeOpen) return `${codeOpen}${super.fg(color, text)}\x1b[49m`;
      if (SYNTAX.has(color) && !highlightingFence()) return text;
      // Quiet fences stay plain: a `diff` fence's added and removed lines too.
      if (DIFF.has(color) && highlightingFence() && currentReading().markdown === "quiet") return text;
      return super.fg(color, text);
    }
    override bg(color: ThemeBg, text: string): string {
      return super.bg(color, color === "userMessageBg" ? text.replace(/\x1b\[(?:\d+;)*49m/g, match => match + bubbleOpen) : text);
    }
  }
  return new PanelTheme({ ...fg, accent: p.accent, border: p.line, borderAccent: p.accent, borderMuted: p.line,
    muted: p.muted, dim: p.muted, success: p.success, warning: p.warning, error: p.error,
    ...markdownInks(p),
    toolTitle: p.accent, toolDiffAdded: p.success, toolDiffRemoved: p.error, toolDiffContext: p.diffContext,
    thinkingText: p.muted,
    searchMatchText: p.searchText, scrollbarTrack: p.line, scrollbarThumb: p.rule,
  }, { ...bg, userMessageBg: p.bubble, selectedBg: p.selected, searchMatchBg: p.searchBack }, mode,
  { name, appearance: p.appearance });
}
