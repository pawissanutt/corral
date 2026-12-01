// Reading presentation for Pi's Markdown: Quiet or Colorful Markdown inks, syntax colours for language-tagged fences
// only, and reading marks (review cue labels and personal phrases). Everything here is a presentation hook on Pi's
// Markdown theme: no text is added to a message, a prompt, the stored transcript or a copy.
import { highlightCode, setMarkdownThemeHooks } from "@earendil-works/pi-coding-agent";
import type { MarkdownInlineMark, MarkdownMarkContext } from "@earendil-works/pi-tui";
import { eachToken, KIND_COUNT, TokenKind, type Grammar, type Registry } from "limn-hl";
import { all as allLanguages } from "limn-hl/lang";
import { ansi, contrastRatio, PACKAGED, type PanelPalette } from "./appearance.ts";
import { tokenMarks, type MarkKind } from "./reading-marks.ts";
import { themeCatalog, type ThemeRole } from "./theme-catalog.ts";

/** `colorful` paints Markdown with the palette's Markdown and syntax accents; `quiet` reads in body ink and type. */
export type MarkdownStyle = "colorful" | "quiet";
export interface ReadingPreferences {
  readonly markdown: MarkdownStyle;
  /** Review cue labels (`Decision:`, `Warning:`, `Blocker:`, `Next step:`) at a paragraph's start. */
  readonly reviewCues: boolean;
  /** The effective personal phrases: validated, at most 32, first case-folded occurrence only. */
  readonly phrases: readonly string[];
}
export const DEFAULT_READING: ReadingPreferences = { markdown: "colorful", reviewCues: true, phrases: [] };
export function isMarkdownStyle(value: unknown): value is MarkdownStyle {
  return value === "colorful" || value === "quiet";
}

let reading: ReadingPreferences = DEFAULT_READING;
let palette: PanelPalette = PACKAGED.dark;
/** The reading options this terminal renders with. The caller repaints (Pi's theme change invalidates messages). */
export function setReading(next: ReadingPreferences): void { reading = next; }
export function currentReading(): ReadingPreferences { return reading; }
/** The palette marks and fences paint with; the panels set it with every other surface. */
export function setReadingPalette(next: PanelPalette): void { palette = next; }

/**
 * Ink of a catalog role drawn straight on the canvas or the user bubble: the catalog checks Markdown and review inks on
 * both, but syntax inks only on `code_background`, which a terminal fence does not paint. A role not readable on both
 * reads as body text there.
 */
export function canvasInk(id: PanelPalette["id"], role: ThemeRole): string {
  const roles = themeCatalog.presets[id].roles;
  const ink = roles[role];
  return [roles.background, roles.surface_user].every(bg => contrastRatio(ink, bg) >= 4.5) ? ink : roles.text;
}

/**
 * Colorful inline code where the catalog's inline-code ink alone fails the canvas/bubble check (the palette then reads
 * it in body ink): the catalog's inline-code pair instead, its ink on its own fill, when that pair is readable.
 * Undefined where the ink alone is readable, under Quiet and under the terminal's default colours.
 */
export function inlineCodePair(p: PanelPalette, style: MarkdownStyle = reading.markdown): { ink: string; fill: string } | undefined {
  if (p.ink !== "catalog" || style === "quiet" || p.code !== p.text) return undefined;
  const roles = themeCatalog.presets[p.id].roles;
  const pair = { ink: roles.markdown_inline_code_text, fill: roles.markdown_inline_code_background };
  return contrastRatio(pair.ink, pair.fill) >= 4.5 ? pair : undefined;
}

/** Markdown and syntax token inks for Pi's theme under `style`; empty under the terminal's default colours. */
export function markdownInks(p: PanelPalette, style: MarkdownStyle = reading.markdown): Record<string, string> {
  if (p.ink !== "catalog") return {};
  const ink = (role: ThemeRole) => canvasInk(p.id, role);
  const quiet = style === "quiet";
  const syntax = (role: ThemeRole) => quiet ? "" : ink(role);
  return {
    mdHeading: quiet ? p.text : ink("markdown_heading"), mdLink: quiet ? p.text : ink("markdown_link"), mdLinkUrl: p.muted,
    mdCode: inlineCodePair(p, style)?.ink ?? p.code, mdCodeBlock: ink("code_text"), mdCodeBlockBorder: p.muted,
    mdQuote: quiet ? p.text : ink("markdown_quote"), mdQuoteBorder: quiet ? p.line : ink("markdown_quote"),
    mdHr: p.line, mdListBullet: quiet ? p.muted : ink("markdown_bullet"),
    syntaxComment: syntax("syntax_comment"), syntaxKeyword: syntax("syntax_keyword"), syntaxFunction: syntax("syntax_function"),
    syntaxVariable: syntax("syntax_variable"), syntaxString: syntax("syntax_string"), syntaxNumber: syntax("syntax_number"),
    syntaxType: syntax("syntax_type"), syntaxOperator: syntax("syntax_operator"), syntaxPunctuation: syntax("syntax_punctuation"),
  };
}

let fence = false;
/** True only while Pi highlights a Markdown fence: tool rows (read, write) keep their code plain. */
export function highlightingFence(): boolean { return fence; }

/** The theme role each Limn token kind paints with; `undefined` reads in the fence's own code ink. */
const KIND_ROLE: Readonly<Record<TokenKind, ThemeRole | undefined>> = {
  [TokenKind.Plain]: undefined, [TokenKind.Keyword]: "syntax_keyword", [TokenKind.Type]: "syntax_type",
  [TokenKind.Constant]: "syntax_number", [TokenKind.Number]: "syntax_number", [TokenKind.String]: "syntax_string",
  [TokenKind.Escape]: "syntax_string", [TokenKind.Comment]: "syntax_comment", [TokenKind.Func]: "syntax_function",
  [TokenKind.Variable]: "syntax_variable", [TokenKind.Property]: "syntax_variable", [TokenKind.Operator]: "syntax_operator",
  [TokenKind.Punctuation]: "syntax_punctuation", [TokenKind.Section]: "markdown_heading",
  [TokenKind.Inserted]: "diff_added_text", [TokenKind.Deleted]: "diff_removed_text", [TokenKind.Error]: undefined,
};
let limnRegistry: Registry | undefined;
let fenceInks: { palette: PanelPalette; opens: readonly string[] } | undefined;
/** Each token kind's opening SGR under `p`, by kind; "" where the kind reads in the fence's code ink. */
function inksFor(p: PanelPalette): readonly string[] {
  if (fenceInks?.palette === p) return fenceInks.opens;
  const code = canvasInk(p.id, "code_text");
  const opens = Array.from({ length: KIND_COUNT }, (_, kind) => {
    const role = KIND_ROLE[kind as TokenKind];
    const ink = role === undefined ? code : canvasInk(p.id, role);
    return ink === code ? "" : ansi(ink);
  });
  fenceInks = { palette: p, opens };
  return opens;
}

/**
 * One styled row per source line. Each ink run opens and closes on its own row, so a multiline comment or string, a
 * wrapped row, a copy and the prose after the fence never inherit an ink left open. Adjacent pieces in one ink share a
 * run, and blank space between them joins it (a space shows no ink), which keeps rows short for Markdown to wrap.
 */
function limnLines(code: string, grammar: Grammar, registry: Registry, opens: readonly string[]): string[] {
  const lines: string[] = [];
  let row = "", pos = 0, newline = code.indexOf("\n"), runStart = 0, runOpen = "";
  const flush = () => {
    if (pos > runStart) row += runOpen ? `${runOpen}${code.slice(runStart, pos)}\x1b[39m` : code.slice(runStart, pos);
    runStart = pos;
  };
  const blank = (start: number, end: number) => {
    for (let i = start; i < end; i++) { const c = code.charCodeAt(i); if (c !== 32 && c !== 9) return false; }
    return true;
  };
  const add = (end: number, open: string) => {
    while (pos < end) {
      if (newline !== -1 && newline < pos) newline = code.indexOf("\n", pos);
      const stop = newline === -1 || newline >= end ? end : newline;
      if (stop > pos && open !== runOpen && !(open === "" && blank(pos, stop))) { flush(); runOpen = open; }
      pos = stop;
      if (stop === end) break;
      flush(); lines.push(row); row = ""; pos = runStart = stop + 1; runOpen = "";
    }
  };
  eachToken(code, grammar, registry, tok => {
    if (tok.start > pos) add(tok.start, "");
    if (tok.end > pos) add(tok.end, opens[tok.kind] ?? "");
  });
  add(code.length, "");
  flush();
  lines.push(row);
  return lines;
}

/**
 * Markdown's fence highlighter. Limn paints a language it knows in the palette's syntax roles; Pi highlights a known
 * language Limn lacks; untagged and unknown code stays plain. Quiet and the terminal's default colours draw no syntax
 * inks, so their fences skip tokenizing altogether. Tool rows and diffs keep Pi's own highlighter.
 */
export function highlightFence(code: string, lang?: string): string[] {
  if (!lang || reading.markdown === "quiet" || palette.ink !== "catalog") return code.split("\n");
  limnRegistry ??= allLanguages();
  const grammar = limnRegistry.lookup(lang);
  if (grammar) {
    try { return limnLines(code, grammar, limnRegistry, inksFor(palette)); } catch { return code.split("\n"); }
  }
  fence = true;
  try { return highlightCode(code, lang); } finally { fence = false; }
}

const CUE_ROLE: Readonly<Record<Exclude<MarkKind, "personal">, ThemeRole>> = {
  decision: "review_decision", warning: "review_warning", blocker: "review_blocker", "next-step": "review_next_step",
};
/**
 * The style of one mark. Truecolor: a cue label takes its review ink, a personal phrase its paired ink and fill.
 * Terminal default colours: both are underlined (links never carry marks), and the cue label's own words say which.
 */
export function markStyle(kind: MarkKind, p: PanelPalette = palette): (text: string) => string {
  if (p.ink !== "catalog") return text => `\x1b[4m${text}\x1b[24m`;
  if (kind === "personal") {
    const roles = themeCatalog.presets[p.id].roles;
    const open = ansi(roles.personal_mark_background, true) + ansi(roles.personal_mark_text);
    // Markdown closes a fill still open at a wrapped row's end and the wrapper re-opens it on the next row, so the
    // padding and table borders keep their own background.
    return text => `${open}${text}\x1b[39;49m`;
  }
  const open = ansi(canvasInk(p.id, CUE_ROLE[kind]));
  return text => `${open}${text}\x1b[39m`;
}

/**
 * Surfaces whose Markdown is never marked: the owner's own message (its bubble fill would not survive a mark's fill),
 * the agent's thinking, and Pi's changelog. Everything else Markdown draws is prose: replies, summaries, custom messages.
 */
const UNMARKED: ReadonlySet<string> = new Set(["user", "assistant-thinking", "changelog"]);

/** Pi's Markdown `inlineMarks` hook: one top-level block's marks, styled for the current palette. */
export function inlineMarks(block: unknown, context: MarkdownMarkContext): ReadonlyMap<object, readonly MarkdownInlineMark[]> | undefined {
  if (context.surface !== undefined && UNMARKED.has(context.surface)) return undefined;
  const settings = { cues: reading.reviewCues, phrases: reading.phrases };
  if (!settings.cues && settings.phrases.length === 0) return undefined;
  const styles = new Map<MarkKind, (text: string) => string>();
  const style = (kind: MarkKind) => {
    let found = styles.get(kind);
    if (!found) { found = markStyle(kind); styles.set(kind, found); }
    return found;
  };
  const marks = tokenMarks(block, settings, context.open, style);
  return marks.size > 0 ? marks : undefined;
}

/** Install the hooks on every Markdown theme Pi creates from now on. Idempotent; call before the first message. */
export function installReadingHooks(): void {
  setMarkdownThemeHooks({ inlineMarks, highlightCode: highlightFence });
}
