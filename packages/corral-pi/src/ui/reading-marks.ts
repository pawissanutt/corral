// Reading marks v1 (docs/contracts/reading-marks-v1): review cue labels and personal phrases over Markdown prose.
// A pure projection of one parsed top-level Markdown block into prose blocks (paragraphs, headings, table cells), and
// the marked ranges in each. Marks are presentation only: they name ranges of text the renderer already draws, never
// new text, so prompts, the stored transcript and copied text stay exactly as they were.
import { decodeHTMLStrict } from "entities";
import unicode from "../../assets/unicode/reading-marks-17.json" with { type: "json" };

/** At most this many personal phrases, each of 1–64 Unicode scalars. */
export const PHRASE_LIMIT = 32;
export const PHRASE_SCALARS = 64;

export type CueKind = "decision" | "warning" | "blocker" | "next-step";
export type MarkKind = CueKind | "personal";

/** What the owner chose to mark: cue labels on or off, and the effective (already validated) phrase list. */
export interface MarkSettings {
  readonly cues: boolean;
  readonly phrases: readonly string[];
}

/**
 * One run of a block's visible text, entity references decoded. `token` is set for markable text: the parser token the
 * renderer styles. `map` takes each decoded offset, as a range's start or end, to the text the renderer draws.
 */
interface Segment { readonly text: string; readonly token?: object; readonly map?: OffsetMap }
/** Drawn offsets of decoded ones: inside a decoded reference, a start moves to its start and an end to its end. */
interface OffsetMap { readonly start: readonly number[]; readonly end: readonly number[] }
/** A projected prose block: its runs in order, and whether a review cue may start it. */
export interface ProseBlock { readonly segments: readonly Segment[]; readonly cue: boolean }
/** A half-open range in UTF-16 code units of a block's text. */
export interface BlockMark { readonly start: number; readonly end: number; readonly kind: MarkKind }

/** The minimal shape of a `marked` token this projection reads. */
interface Token {
  readonly type: string;
  readonly raw?: string;
  readonly text?: string;
  readonly tokens?: readonly Token[];
  readonly items?: readonly { readonly tokens?: readonly Token[] }[];
  readonly header?: readonly { readonly tokens?: readonly Token[] }[];
  readonly rows?: readonly (readonly { readonly tokens?: readonly Token[] }[])[];
}

const OPAQUE = "\uFFFC";
/** A CommonMark entity or numeric character reference; a name the HTML5 list lacks stays literal. */
const ENTITY = /&(?:#[xX][0-9a-fA-F]{1,6}|#[0-9]{1,7}|[A-Za-z][A-Za-z0-9]{1,31});/g;

/**
 * `text` with its character references decoded, as CommonMark reads text, and the offset map back to `text`. A range
 * that starts or ends inside a decoded reference covers the whole reference.
 */
export function decodeEntities(text: string): { text: string; map?: OffsetMap } {
  if (!text.includes("&")) return { text };
  let out = "", from = 0;
  const start: number[] = [], end: number[] = [];
  const both = (offset: number) => { start.push(offset); end.push(offset); };
  for (const match of text.matchAll(ENTITY)) {
    const decoded = decodeHTMLStrict(match[0]);
    if (decoded === match[0]) continue;
    const at = match.index;
    for (let i = from; i < at; i++) both(i);
    out += text.slice(from, at);
    both(at);
    for (let i = 1; i < decoded.length; i++) { start.push(at); end.push(at + match[0].length); }
    out += decoded;
    from = at + match[0].length;
  }
  if (from === 0) return { text };
  for (let i = from; i <= text.length; i++) both(i);
  return { text: out + text.slice(from), map: { start, end } };
}

/** A block's visible text, as the contract projects it. */
export function blockText(block: ProseBlock): string {
  return block.segments.map(segment => segment.text).join("");
}

function plainText(tokens: readonly Token[] | undefined): string {
  let text = "";
  for (const token of tokens ?? []) {
    if (token.type === "image" || token.type === "html") text += OPAQUE;
    else if (token.type === "br") text += "\n";
    else if (token.type === "checkbox") continue;
    else if (token.tokens?.length) text += plainText(token.tokens);
    else text += token.type === "codespan" ? token.text ?? "" : decodeEntities(token.text ?? "").text;
  }
  return text;
}

function inline(tokens: readonly Token[] | undefined, out: Segment[]): void {
  for (const token of tokens ?? []) {
    switch (token.type) {
      case "text":
        if (token.tokens?.length) inline(token.tokens, out);
        else out.push({ ...decodeEntities(token.text ?? ""), token });
        break;
      case "escape": out.push({ text: token.text ?? "", token }); break;
      case "strong": case "em": case "del": inline(token.tokens, out); break;
      // Opaque: their visible text counts for offsets and boundaries, but no mark starts in or crosses them.
      case "codespan": out.push({ text: token.text ?? "" }); break;
      // An autolink's label is its literal destination text: CommonMark decodes no references there.
      case "link": out.push({ text: token.raw?.startsWith("[") ? plainText(token.tokens) : token.text ?? "" }); break;
      case "image": out.push({ text: OPAQUE }); break;
      // Inline raw HTML (a comment too, though the renderer hides it) is one opaque barrier.
      case "html": out.push({ text: OPAQUE }); break;
      case "br": out.push({ text: "\n" }); break;
      case "checkbox": break;
      default: out.push({ text: token.raw ?? token.text ?? "" });
    }
  }
}

function prose(tokens: readonly Token[] | undefined, cue: boolean, out: ProseBlock[]): void {
  const segments: Segment[] = [];
  inline(tokens, segments);
  out.push({ segments, cue });
}

function blocks(token: Token, out: ProseBlock[]): void {
  switch (token.type) {
    case "paragraph": prose(token.tokens, true, out); break;
    // A tight list item's implicit paragraph.
    case "text": prose(token.tokens?.length ? token.tokens : [token], true, out); break;
    case "heading": prose(token.tokens, false, out); break;
    case "list": for (const item of token.items ?? []) for (const child of item.tokens ?? []) blocks(child, out); break;
    case "blockquote": for (const child of token.tokens ?? []) blocks(child, out); break;
    case "table":
      for (const cell of token.header ?? []) prose(cell.tokens, false, out);
      for (const row of token.rows ?? []) for (const cell of row) prose(cell.tokens, false, out);
      break;
    // Code (any fence), raw HTML blocks, rules, math and spacing are not prose.
    default: break;
  }
}

/** The prose blocks of one top-level `marked` block token, in reading order. */
export function projectBlocks(token: unknown): ProseBlock[] {
  const out: ProseBlock[] = [];
  if (token && typeof token === "object" && typeof (token as Token).type === "string") blocks(token as Token, out);
  return out;
}

// --- Matching -------------------------------------------------------------------------------------------------------

// Pinned Unicode 17 data (assets/unicode/generate_reading_marks.py), never the runtime's own tables.
if (unicode.unicode !== "17.0.0") throw new Error("Unsupported reading-marks Unicode data");
/** Default simple case folding, statuses C and S. */
const FOLD = new Map<number, number>();
for (let i = 0; i < unicode.fold.length; i += 2) FOLD.set(unicode.fold[i] ?? 0, unicode.fold[i + 1] ?? 0);
/** Inclusive code point ranges of L*, M*, N* and Pc, sorted. */
const WORD_RANGES: readonly number[] = unicode.word;
/** Whether `scalar` is a word character: Unicode 17 categories L*, M*, N* or Pc. */
export function isWordScalar(scalar: string): boolean {
  const code = scalar.codePointAt(0);
  if (code === undefined) return false;
  let low = 0, high = WORD_RANGES.length / 2 - 1;
  while (low <= high) {
    const mid = (low + high) >> 1;
    if (code < (WORD_RANGES[2 * mid] ?? 0)) high = mid - 1;
    else if (code > (WORD_RANGES[2 * mid + 1] ?? 0)) low = mid + 1;
    else return true;
  }
  return false;
}
/** Unicode White_Space without LF, which is a break and never skipped. */
const LEADING_SPACE = /[\t\v\f\r \u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]/;
const CUES: readonly (readonly [string, CueKind])[] = [
  ["decision:", "decision"], ["warning:", "warning"], ["blocker:", "blocker"], ["next step:", "next-step"],
];
/** One scalar's Unicode 17 default simple case fold (no multi-scalar expansion, no normalization). */
export function foldScalar(scalar: string): string {
  const code = scalar.codePointAt(0) ?? 0, folded = FOLD.get(code);
  return folded === undefined ? scalar : String.fromCodePoint(folded);
}
const fold = (text: string): string[] => Array.from(text, foldScalar);

/** The settings' phrases, folded once per list. */
const foldedPhrases = new WeakMap<readonly string[], readonly (readonly string[])[]>();
function folded(phrases: readonly string[]): readonly (readonly string[])[] {
  let list = foldedPhrases.get(phrases);
  if (!list) { list = phrases.map(fold); foldedPhrases.set(phrases, list); }
  return list;
}

/** The enabled cue at the start of a cue-eligible block: the label through its colon, in markable text only. */
function cueAt(block: ProseBlock): BlockMark | undefined {
  if (!block.cue) return undefined;
  let at = 0, start = -1;
  for (const segment of block.segments) {
    if (start < 0) {
      // Leading white space must be markable text too; anything else before the label ends the search.
      // Anything opaque before the label (even an empty link) means no cue.
      if (!segment.token) return undefined;
      let lead = 0;
      while (lead < segment.text.length && LEADING_SPACE.test(segment.text[lead] ?? "")) lead++;
      if (lead === segment.text.length) { at += lead; continue; }
      start = at + lead;
    }
    break;
  }
  if (start < 0) return undefined;
  const text = blockText(block);
  for (const [label, kind] of CUES) {
    const found = text.slice(start, start + label.length);
    if (found.length !== label.length || found.replace(/[A-Z]/g, c => c.toLowerCase()) !== label) continue;
    if (!markable(block, start, start + label.length)) return undefined;
    return { start, end: start + label.length, kind };
  }
  return undefined;
}

/** Whether every code unit of [start, end) lies in markable text. */
function markable(block: ProseBlock, start: number, end: number): boolean {
  let at = 0;
  for (const segment of block.segments) {
    const next = at + segment.text.length;
    if (!segment.token && next > start && at < end) return false;
    at = next;
    if (at >= end) break;
  }
  return true;
}

/** Marks of one prose block, ordered: the cue label first reserved, then personal phrases left to right. */
export function markBlock(block: ProseBlock, settings: MarkSettings): BlockMark[] {
  const marks: BlockMark[] = [];
  const cue = settings.cues ? cueAt(block) : undefined;
  if (cue) marks.push(cue);
  const phrases = folded(settings.phrases);
  if (phrases.length === 0) return marks;
  const text = blockText(block);
  // Scalars with their UTF-16 offsets, and which are markable.
  const scalars = Array.from(text), offsets: number[] = [];
  let unit = 0;
  for (const scalar of scalars) { offsets.push(unit); unit += scalar.length; }
  offsets.push(unit);
  const foldedText = scalars.map(foldScalar);
  const free: boolean[] = [];
  // Empty opaque runs (such as `[](#)`) take no offset but still divide the words around them.
  const barriers: number[] = [];
  {
    let at = 0, index = 0;
    for (const segment of block.segments) {
      const next = at + segment.text.length;
      if (!segment.token && segment.text === "") barriers.push(at);
      while (index < scalars.length && (offsets[index] ?? 0) < next) { free.push(segment.token !== undefined); index++; }
      at = next;
    }
  }
  const word = (index: number) => index >= 0 && index < scalars.length && isWordScalar(scalars[index] ?? "");
  const personal: BlockMark[] = [];
  for (let s = 0; s < scalars.length;) {
    let best = 0;
    // Both ends need a boundary: the scalar just outside is absent or not a word character, even for punctuation.
    if (!word(s - 1)) {
      for (const phrase of phrases) {
        const n = phrase.length;
        if (n <= best || s + n > scalars.length || word(s + n)) continue;
        let ok = true;
        for (let k = 0; k < n && ok; k++) ok = foldedText[s + k] === phrase[k] && free[s + k] === true;
        const start = offsets[s] ?? 0, end = offsets[s + n] ?? 0;
        if (!ok || cue && start < cue.end && end > cue.start || barriers.some(at => at > start && at < end)) continue;
        best = n;
      }
    }
    if (best > 0) {
      personal.push({ start: offsets[s] ?? 0, end: offsets[s + best] ?? 0, kind: "personal" });
      s += best;
    } else s++;
  }
  return [...marks, ...personal];
}

/** Whether a block token ends in prose: a streaming source's provisional text block is then its last prose block. */
function endsInProse(token: Token | undefined): boolean {
  switch (token?.type) {
    case "paragraph": case "text": case "heading": case "table": return true;
    case "list": return endsInProse(token.items?.at(-1)?.tokens?.at(-1));
    case "blockquote": return endsInProse(token.tokens?.filter(child => child.type !== "space").at(-1));
    default: return false;
  }
}

/**
 * Projected blocks of a top-level token and their marks. While the source still streams (`open`), the last block is
 * provisional and unmarked when the token ends in prose; a token ending in a fence or rule has no open prose.
 */
export function markToken(token: unknown, settings: MarkSettings, open = false): { blocks: ProseBlock[]; marks: BlockMark[][] } {
  const projected = projectBlocks(token);
  const tail = open && endsInProse(token as Token) ? projected.length - 1 : -1;
  const marks = projected.map((block, index) => index === tail ? [] : markBlock(block, settings));
  return { blocks: projected, marks };
}

/**
 * The marks of a top-level token as ranges of the inline tokens the renderer styles: each block mark split at its text
 * tokens, with offsets into each token's own text.
 */
export function tokenMarks<S>(token: unknown, settings: MarkSettings, open: boolean, style: (kind: MarkKind) => S):
  Map<object, { start: number; end: number; style: S }[]> {
  const result = new Map<object, { start: number; end: number; style: S }[]>();
  if (!settings.cues && settings.phrases.length === 0) return result;
  const { blocks: projected, marks } = markToken(token, settings, open);
  projected.forEach((block, index) => {
    const blockMarks = marks[index] ?? [];
    if (blockMarks.length === 0) return;
    let at = 0;
    for (const segment of block.segments) {
      const next = at + segment.text.length;
      if (segment.token) {
        for (const mark of blockMarks) {
          const start = Math.max(mark.start, at), end = Math.min(mark.end, next);
          if (start >= end) continue;
          const list = result.get(segment.token) ?? [], map = segment.map;
          // Offsets into the text the renderer draws, which may still spell an entity out.
          const local = (offsets: readonly number[] | undefined, offset: number) => offsets?.[offset - at] ?? offset - at;
          list.push({ start: local(map?.start, start), end: local(map?.end, end), style: style(mark.kind) });
          result.set(segment.token, list);
        }
      }
      at = next;
    }
  });
  for (const list of result.values()) list.sort((a, b) => a.start - b.start);
  return result;
}

// --- Settings -------------------------------------------------------------------------------------------------------

// Lone surrogates are not Unicode scalar values.
const INVALID_PHRASE = /[\p{Cc}\p{Zl}\p{Zp}\p{Cs}]/u;
/** A phrase as the editor would accept it: trimmed of U+0020 only; undefined when invalid. */
export function phraseEntry(value: unknown): string | undefined {
  if (typeof value !== "string") return undefined;
  const trimmed = value.replace(/^ +| +$/g, "");
  const length = [...trimmed].length;
  return length === 0 || length > PHRASE_SCALARS || INVALID_PHRASE.test(trimmed) ? undefined : trimmed;
}
/** A saved list read tolerantly: the first 32 entries, invalid ones skipped, the first of each case-folded literal kept. */
export function effectivePhrases(input: unknown): string[] {
  if (!Array.isArray(input)) return [];
  const seen = new Set<string>(), out: string[] = [];
  for (const raw of input.slice(0, PHRASE_LIMIT)) {
    const phrase = phraseEntry(raw);
    if (phrase === undefined) continue;
    const key = fold(phrase).join("");
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(phrase);
  }
  return out;
}
