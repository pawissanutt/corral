// Settings › Appearance & reading: the palette, Quiet/Colorful Markdown, review cues and personal phrases edited
// together beside a preview of the shared sample review (`assets/themes/sample-review.md`, the app's too). Every
// change shows at once in this terminal, preview and transcript alike, and is saved only by Apply; Cancel (Esc) puts
// back exactly what this terminal showed when the editor opened. Keyboard-only: ↑↓ select, ←→ or Space change,
// Enter opens a list or acts, Esc steps back.
import { getMarkdownTheme } from "@earendil-works/pi-coding-agent";
import { decodeKittyPrintable, getKeybindings, Markdown, matchesKey, truncateToWidth, visibleWidth } from "@earendil-works/pi-tui";
import sampleReview from "../../assets/themes/sample-review.md" with { type: "text" };
import { APPEARANCE_CHOICES, appearanceLabel, canonicalAppearance, presetFor, type Appearance, type TerminalSupport } from "./appearance.ts";
import { keyData, keyLabel, piKey } from "./keymap.ts";
import type { DialogHint } from "./owner-dialog-parts.ts";
import { bold, listRow, wrap } from "./panel-parts.ts";
import { pad, plainLabel, PANEL_BLUE, PANEL_ERROR, PANEL_LINE, PANEL_MUTED, PANEL_SUCCESS, PANEL_TEXT, PANEL_WARNING } from "./panels-view.ts";
import { effectivePhrases, PHRASE_LIMIT, PHRASE_SCALARS, phraseEntry } from "./reading-marks.ts";
import { DEFAULT_READING, type MarkdownStyle, type ReadingPreferences } from "./reading-theme.ts";
import { themeCatalog } from "./theme-catalog.ts";

/** The shared preview: the same review the app's appearance editor shows. */
export const SAMPLE_REVIEW: string = sampleReview;

/** What this editor changes: the palette and the reading options. */
export interface Look {
  readonly appearance: Appearance;
  readonly reading: ReadingPreferences;
}
export const DEFAULT_LOOK: Look = { appearance: "dark", reading: DEFAULT_READING };
/** This terminal's look: what it shows now, and showing another without saving it. */
export interface LookControl {
  current(): Look;
  show(look: Look): void;
}
export interface EditorStatus { readonly tone: "muted" | "success" | "warning" | "error"; readonly text: string }
export interface AppearanceEditorOptions {
  readonly look: LookControl;
  /** The saved look, as last read. */
  readonly saved: () => Look;
  /** Saves every field of `look` that differs from `saved`; rejects with an owner-readable Error. */
  readonly save: (look: Look, saved: Look) => Promise<void>;
  readonly terminal: () => TerminalSupport;
  /** The sample review drawn `width` cells wide with this terminal's Markdown theme now. */
  readonly preview?: (markdown: string, width: number) => string[];
  readonly changed: () => void;
  /** The editor is finished (applied or cancelled); the page shows `status` beside the setting. */
  readonly done: (status: EditorStatus, saved?: Look) => void;
}

type Field = "palette" | "markdown" | "cues" | "phrases" | "reset" | "apply" | "cancel";
const FIELDS: readonly Field[] = ["palette", "markdown", "cues", "phrases", "reset", "apply", "cancel"];
type Mode =
  | { readonly kind: "fields" }
  /** The palette list: highlighting a palette shows it; Esc puts back `before`. */
  | { readonly kind: "palette"; index: number; readonly before: Appearance }
  /** The phrase list: 0 is "Add a phrase", `i + 1` the i-th phrase. */
  | { readonly kind: "phrases"; index: number }
  | { readonly kind: "input"; text: string };

/** Main-view cells from which the preview stands beside the controls. */
const WIDE = 84;
const CONTROLS_MIN = 34, CONTROLS_MAX = 46;
const LABEL = 12;
const PASTE_START = "\x1b[200~", PASTE_END = "\x1b[201~";
const STYLE_LABEL: Readonly<Record<MarkdownStyle, string>> = { colorful: "Colorful", quiet: "Quiet" };

const muted = (text: string) => PANEL_MUTED + text + PANEL_TEXT;
const message = (error: unknown) => plainLabel(error instanceof Error ? error.message : String(error)) || "unknown error";
const TONE: Readonly<Record<EditorStatus["tone"], () => string>> = {
  muted: () => PANEL_MUTED, success: () => PANEL_SUCCESS, warning: () => PANEL_WARNING, error: () => PANEL_ERROR,
};
function rule(head: string, width: number): string {
  const label = truncateToWidth(bold(head), Math.max(1, width - 2), "…");
  return `${PANEL_MUTED}${label} ${PANEL_LINE}${"─".repeat(Math.max(0, width - visibleWidth(label) - 1))}${PANEL_TEXT}`;
}
const sameLook = (a: Look, b: Look) => canonicalAppearance(a.appearance) === canonicalAppearance(b.appearance)
  && a.reading.markdown === b.reading.markdown && a.reading.reviewCues === b.reading.reviewCues
  && a.reading.phrases.length === b.reading.phrases.length && a.reading.phrases.every((phrase, i) => phrase === b.reading.phrases[i]);
/** One line for a look: `Dracula Dark · Colorful · cues on · 2 phrases`. */
export function lookSummary(look: Look): string {
  const count = look.reading.phrases.length;
  return [appearanceLabel(look.appearance), STYLE_LABEL[look.reading.markdown], `cues ${look.reading.reviewCues ? "on" : "off"}`,
    count === 0 ? "no phrases" : count === 1 ? "1 phrase" : `${count} phrases`].join(" · ");
}

function defaultPreview(markdown: string, width: number): string[] {
  try { return [...new Markdown(markdown, 0, 0, getMarkdownTheme()).render(width)]; } catch { return [...wrap(markdown, width)]; }
}

/** One open editor; the Settings page draws it under its back line and gives it every key. */
export class AppearanceEditor {
  /** What this terminal showed at open: Cancel restores exactly this. */
  private readonly original: Look;
  private draft: Look;
  private field: Field = "palette";
  private mode: Mode = { kind: "fields" };
  private status: EditorStatus | undefined;
  private saving = false;
  private live = true;
  /** First preview row shown when the preview is taller than its room (PgUp/PgDn). */
  private scroll = 0;
  /** Tab: the preview alone fills the area (a short or narrow pane), until Tab or Esc. */
  private previewOnly = false;

  constructor(private readonly options: AppearanceEditorOptions) {
    this.original = options.look.current();
    this.draft = this.original;
  }

  /** Leave without saving: this terminal shows what it showed at open. Idempotent. */
  cancel(): void {
    if (!this.live) return;
    this.live = false;
    this.options.look.show(this.original);
  }

  private show(next: Look): void {
    this.draft = next;
    this.options.look.show(next);
  }
  private reading(patch: Partial<ReadingPreferences>): void {
    this.show({ ...this.draft, reading: { ...this.draft.reading, ...patch } });
  }

  hints(): DialogHint[] {
    const hint = (binding: string, label: string, key = keyLabel(binding)): DialogHint[] => {
      const data = keyData(binding);
      return data ? [{ key, label, data }] : [];
    };
    const confirm = piKey("tui.select.confirm") ?? "enter", cancel = piKey("tui.select.cancel") ?? "escape";
    const mode = this.mode.kind;
    if (this.previewOnly) return [...hint("tab", "controls"), ...hint("down", "scroll", "↑↓"), ...hint("pageDown", "page", "PgUp/PgDn")];
    if (mode === "input") return [...hint(confirm, "add"), ...hint(cancel, "back")];
    if (mode === "palette") return [...hint(confirm, "keep"), ...hint(cancel, "back"), ...hint("down", "preview", "↑↓")];
    if (mode === "phrases") {
      return [...hint(confirm, this.mode.index === 0 ? "add" : "remove"), ...hint(cancel, "back"), ...hint("down", "select", "↑↓")];
    }
    const enter = this.field === "apply" ? "apply" : this.field === "cancel" ? "cancel" : this.field === "reset" ? "reset"
      : this.field === "palette" || this.field === "phrases" ? "open" : "change";
    return [...hint(confirm, enter), ...hint(cancel, "cancel"), ...hint("down", "select", "↑↓"),
      ...(this.field === "palette" || this.field === "markdown" || this.field === "cues" ? hint("right", "change", "←→") : []),
      ...hint("tab", "preview only"), ...hint("pageDown", "scroll preview", "PgDn")];
  }

  /** One key; Apply and Cancel finish through `done`. */
  handleInput(data: string): void {
    if (!this.live) return;
    const keys = getKeybindings();
    const is = (binding: string, key: string) => keys.matches(data, binding as never) || matchesKey(data, key as never);
    if (this.mode.kind !== "input" && matchesKey(data, "tab")) { this.previewOnly = !this.previewOnly; return; }
    if (this.previewOnly && (keys.matches(data, "tui.select.cancel") || matchesKey(data, "escape"))) { this.previewOnly = false; return; }
    if (this.previewOnly && (keys.matches(data, "tui.select.up") || matchesKey(data, "up"))) { this.scroll = Math.max(0, this.scroll - 1); return; }
    if (this.previewOnly && (keys.matches(data, "tui.select.down") || matchesKey(data, "down"))) { this.scroll += 1; return; }
    if (is("tui.select.pageDown", "pageDown")) { this.scroll += 5; return; }
    if (is("tui.select.pageUp", "pageUp")) { this.scroll = Math.max(0, this.scroll - 5); return; }
    if (this.previewOnly) return;
    const cancel = is("tui.select.cancel", "escape"), confirm = is("tui.select.confirm", "enter") || data === "\r" || data === "\n";
    const up = is("tui.select.up", "up"), down = is("tui.select.down", "down");
    const mode = this.mode;
    if (mode.kind === "input") {
      if (cancel) { this.mode = { kind: "phrases", index: 0 }; return; }
      if (confirm) { this.addPhrase(mode.text); return; }
      if (matchesKey(data, "backspace")) { mode.text = [...mode.text].slice(0, -1).join(""); return; }
      // Typed or pasted text is added whole or not at all: a line break or control character is said, not dropped.
      const pasted = data.startsWith(PASTE_START);
      const text = pasted ? data.slice(PASTE_START.length).replace(PASTE_END, "") : decodeKittyPrintable(data) ?? data;
      if (!text || (!pasted && text.startsWith("\x1b"))) return;
      if (/[\u0000-\u001f\u007f-\u009f\u2028\u2029]/.test(text)) {
        this.status = { tone: "warning", text: "A phrase is one line of text; nothing was added to it." };
        return;
      }
      mode.text += text;
      return;
    }
    if (mode.kind === "palette") {
      if (cancel) { this.show({ ...this.draft, appearance: mode.before }); this.mode = { kind: "fields" }; return; }
      if (confirm) { this.mode = { kind: "fields" }; return; }
      if (up || down) {
        mode.index = Math.max(0, Math.min(APPEARANCE_CHOICES.length - 1, mode.index + (up ? -1 : 1)));
        this.show({ ...this.draft, appearance: APPEARANCE_CHOICES[mode.index]!.value });
      }
      return;
    }
    if (mode.kind === "phrases") {
      const count = this.draft.reading.phrases.length;
      if (cancel) { this.mode = { kind: "fields" }; return; }
      if (up || down) { mode.index = Math.max(0, Math.min(count, mode.index + (up ? -1 : 1))); return; }
      const remove = matchesKey(data, "delete") || matchesKey(data, "backspace");
      if (mode.index === 0 && confirm) { this.startInput(); return; }
      if (mode.index > 0 && (confirm || remove)) {
        const phrase = this.draft.reading.phrases[mode.index - 1];
        this.reading({ phrases: this.draft.reading.phrases.filter((_, i) => i !== mode.index - 1) });
        mode.index = Math.min(mode.index, this.draft.reading.phrases.length);
        this.status = { tone: "muted", text: `Removed “${plainLabel(phrase ?? "")}”.` };
      }
      return;
    }
    if (cancel) { this.finishCancel(); return; }
    if (up || down) {
      const at = FIELDS.indexOf(this.field);
      this.field = FIELDS[Math.max(0, Math.min(FIELDS.length - 1, at + (up ? -1 : 1)))]!;
      return;
    }
    const left = matchesKey(data, "left"), right = matchesKey(data, "right"), space = (decodeKittyPrintable(data) ?? data) === " ";
    if (left || right || space) { this.step(left ? -1 : 1); return; }
    if (confirm) this.act();
  }

  /** ←/→/Space on a field: the previous or next value, shown at once. */
  private step(delta: number): void {
    if (this.field === "palette") {
      const at = APPEARANCE_CHOICES.findIndex(choice => choice.value === canonicalAppearance(this.draft.appearance));
      const next = APPEARANCE_CHOICES[(Math.max(0, at) + delta + APPEARANCE_CHOICES.length) % APPEARANCE_CHOICES.length]!;
      this.show({ ...this.draft, appearance: next.value });
    } else if (this.field === "markdown") this.reading({ markdown: this.draft.reading.markdown === "colorful" ? "quiet" : "colorful" });
    else if (this.field === "cues") this.reading({ reviewCues: !this.draft.reading.reviewCues });
  }

  private act(): void {
    switch (this.field) {
      case "palette": {
        const at = APPEARANCE_CHOICES.findIndex(choice => choice.value === canonicalAppearance(this.draft.appearance));
        this.mode = { kind: "palette", index: Math.max(0, at), before: this.draft.appearance };
        return;
      }
      case "markdown": case "cues": this.step(1); return;
      case "phrases": this.mode = { kind: "phrases", index: 0 }; return;
      case "reset":
        this.show(DEFAULT_LOOK);
        this.status = { tone: "muted", text: "Defaults shown: Corral Dark, Colorful, cues on, no phrases. Apply saves them." };
        return;
      case "apply": this.apply(); return;
      case "cancel": this.finishCancel(); return;
    }
  }

  private startInput(): void {
    if (this.draft.reading.phrases.length >= PHRASE_LIMIT) {
      this.status = { tone: "warning", text: `At most ${PHRASE_LIMIT} phrases; remove one first.` };
      return;
    }
    this.status = undefined;
    this.mode = { kind: "input", text: "" };
  }

  /** The editor rejects an invalid, duplicate or excess phrase whole; it never truncates one. */
  private addPhrase(text: string): void {
    const phrase = phraseEntry(text), phrases = this.draft.reading.phrases;
    if (phrase === undefined) {
      this.status = { tone: "warning", text: [...text.trim()].length > PHRASE_SCALARS
        ? `A phrase has at most ${PHRASE_SCALARS} characters.` : "Type a word or phrase (no line breaks)." };
      return;
    }
    if (phrases.length >= PHRASE_LIMIT) { this.status = { tone: "warning", text: `At most ${PHRASE_LIMIT} phrases.` }; return; }
    if (effectivePhrases([...phrases, phrase]).length === phrases.length) {
      this.status = { tone: "warning", text: `“${plainLabel(phrase)}” is already in the list (case does not matter).` };
      return;
    }
    this.reading({ phrases: [...phrases, phrase] });
    this.mode = { kind: "phrases", index: this.draft.reading.phrases.length };
    this.status = { tone: "muted", text: `Added “${plainLabel(phrase)}”; Apply saves it.` };
  }

  private finishCancel(): void {
    if (!this.live) return;
    const changed = !sameLook(this.draft, this.original);
    this.cancel();
    this.options.done({ tone: "muted", text: changed ? "Cancelled · this terminal shows what it showed before." : "Nothing changed." });
  }

  private apply(): void {
    if (this.saving) { this.status = { tone: "muted", text: "Wait for the save in progress." }; return; }
    const saved = this.options.saved(), draft = this.draft;
    if (sameLook(draft, saved)) {
      this.live = false;
      this.options.done({ tone: "muted", text: `${lookSummary(draft)} is already saved.` });
      return;
    }
    this.saving = true;
    this.status = { tone: "muted", text: "Saving…" };
    this.options.save(draft, saved).then(() => {
      if (!this.live) return;
      this.live = false;
      this.options.done({ tone: "success", text: `Saved · ${lookSummary(draft)} for new Corral Pi terminals on this device, and in this one now.` }, draft);
    }, error => {
      if (!this.live) return;
      this.status = { tone: "error", text: `Not saved · ${message(error)}` };
    }).finally(() => {
      this.saving = false;
      this.options.changed();
    });
  }

  /** What this terminal cannot show, said rather than silently ignored. */
  private limits(): string[] {
    const terminal = this.options.terminal(), notes: string[] = [];
    if (this.draft.appearance === "system") {
      const id = presetFor("system", terminal);
      notes.push(`System follows this terminal's ${terminal.appearance} background (dark when it reports none): `
        + `${themeCatalog.presets[id].label} now. Choosing System's light and dark palettes is app-only.`);
    }
    if (terminal.colors !== "catalog") {
      notes.push("No truecolor here: every palette shows in this terminal's own colors, Quiet and Colorful read alike, "
        + "and cues and phrases are underlined. The palette is still saved for truecolor terminals.");
    }
    return notes;
  }

  private fieldRows(width: number): string[] {
    const r = this.draft.reading, count = r.phrases.length;
    const value: Readonly<Record<Field, [string, string]>> = {
      palette: ["Palette", `‹ ${appearanceLabel(this.draft.appearance)} ›`],
      markdown: ["Markdown", `‹ ${STYLE_LABEL[r.markdown]} ›`],
      cues: ["Review cues", `‹ ${r.reviewCues ? "On" : "Off"} ›`],
      phrases: ["Phrases", count === 0 ? "none ›" : `${count} ›`],
      reset: ["Reset to defaults", ""],
      apply: ["Apply", this.saving ? "saving…" : sameLook(this.draft, this.options.saved()) ? "saved" : "save"],
      cancel: ["Cancel", "restore"],
    };
    const focused = this.mode.kind === "fields";
    return FIELDS.map(id => {
      const [label, shown] = value[id], selected = id === this.field;
      const left = id === "reset" || id === "apply" || id === "cancel" ? `${PANEL_BLUE}${label}${PANEL_TEXT}` : pad(label, LABEL);
      return listRow(selected ? bold(left) : left, `${PANEL_BLUE}${shown}${PANEL_TEXT}`, selected, width, focused);
    });
  }

  private listRows(width: number, budget: number): string[] {
    const mode = this.mode, lines: string[] = [];
    if (mode.kind === "palette") {
      lines.push(rule("PALETTE", width));
      const room = Math.max(3, budget - 1), first = Math.max(0, Math.min(APPEARANCE_CHOICES.length - room, mode.index - Math.floor(room / 2)));
      APPEARANCE_CHOICES.slice(first, first + room).forEach((choice, i) => {
        const index = first + i, mark = choice.value === canonicalAppearance(mode.before) ? `${PANEL_BLUE}●${PANEL_TEXT}` : muted("○");
        lines.push(listRow(`${mark} ${index === mode.index ? bold(choice.label) : choice.label}`, choice.note && width >= 48 ? muted(choice.note) : "",
          index === mode.index, width, true));
      });
      return lines;
    }
    if (mode.kind === "phrases" || mode.kind === "input") {
      const phrases = this.draft.reading.phrases;
      lines.push(rule(`PHRASES · ${phrases.length}/${PHRASE_LIMIT}`, width));
      if (mode.kind === "input") {
        const lead = `${PANEL_BLUE}add ›${PANEL_TEXT} `, room = Math.max(1, width - visibleWidth(lead) - 2);
        const text = truncateToWidth(plainLabel(mode.text), room - 1, "…", false);
        lines.push(lead + text + "\x1b[7m \x1b[27m" + (mode.text ? "" : muted(" type a word or phrase")));
        lines.push(muted("Matched whole, ignoring case; no wildcards."));
        return lines;
      }
      const index = mode.index, room = Math.max(2, budget - 1);
      const items = ["+ Add a phrase", ...phrases.map(phrase => plainLabel(phrase))];
      const first = Math.max(0, Math.min(items.length - room, index - Math.floor(room / 2)));
      items.slice(first, first + room).forEach((item, i) => lines.push(listRow(first + i === index ? bold(item) : item,
        first + i > 0 && first + i === index ? muted("Del removes") : "", first + i === index, width, true)));
      if (!phrases.length) lines.push(muted("No phrases yet: added ones are marked in replies."));
      return lines;
    }
    return [rule("APPEARANCE & READING", width), ...this.fieldRows(width)];
  }

  /** The controls (or the open list), the limits and status, then the preview; beside it from WIDE cells. */
  render(width: number, rows: number): string[] {
    const w = Math.max(1, width), wide = w >= WIDE;
    const controlsWidth = wide ? Math.max(CONTROLS_MIN, Math.min(CONTROLS_MAX, Math.floor(w * 0.42))) : w;
    const budget = rows > 0 ? rows : Number.POSITIVE_INFINITY;
    let list = this.listRows(controlsWidth, Math.min(budget, 14));
    // A short pane keeps the selected row in view, and narrow, a row for "Tab shows the preview".
    const listRoom = Math.max(1, wide ? budget : budget - 1);
    if (list.length > listRoom) {
      const at = Math.max(0, list.findIndex(line => line.includes("▌")));
      const first = Math.max(0, Math.min(list.length - listRoom, at - Math.floor(listRoom / 2)));
      list = list.slice(first, first + listRoom);
    }
    // The outcome first, then what this terminal cannot show, then where Apply saves.
    const extras: string[] = [], limits = this.limits();
    if (this.status) extras.push(...wrap(TONE[this.status.tone]() + this.status.text + PANEL_TEXT, controlsWidth));
    for (const note of limits) extras.push(...wrap(muted(note), controlsWidth));
    extras.push(...wrap(muted("Saved on this device only; never in a workspace or the daemon."), controlsWidth));
    const fitsPreview = wide || budget - list.length - extras.length - 2 >= 2;
    // A pane too short for the preview and the notes says where both are: Tab shows them, scrolling, in its place.
    const tabText = limits.length ? "Tab: preview and terminal limits." : "Tab shows the preview.";
    const tab = fitsPreview ? [] : [muted(truncateToWidth(tabText, controlsWidth, "…"))];
    const controls = [...list, ...tab, ...(fitsPreview ? extras : extras.slice(0, Math.max(0, budget - list.length - tab.length)))];
    const previewWidth = wide && !this.previewOnly ? Math.max(1, w - controlsWidth - 3) : w;
    const head = rule("PREVIEW · sample review", previewWidth);
    const sample = (this.options.preview ?? defaultPreview)(SAMPLE_REVIEW, previewWidth);
    // Preview only: this terminal's limits come first, so the pane's one view shows everything the editor says.
    const drawn = this.previewOnly && limits.length
      ? [...limits.flatMap(note => wrap(muted(note), w)), "", rule("SAMPLE REVIEW", w), ...sample] : sample;
    const room = this.previewOnly ? budget - 1 : wide ? budget - 1 : budget - controls.length - 2;
    let preview = drawn;
    if (Number.isFinite(room) && drawn.length > room) {
      const show = Math.max(1, room - 1);
      this.scroll = Math.min(this.scroll, Math.max(0, drawn.length - show));
      const keys = this.previewOnly ? "↑↓ PgUp/PgDn" : "PgUp/PgDn";
      preview = [...drawn.slice(this.scroll, this.scroll + show), muted(`${keys} · rows ${this.scroll + 1}–${Math.min(drawn.length, this.scroll + show)} of ${drawn.length}`)];
    } else this.scroll = 0;
    const lines: string[] = [];
    if (this.previewOnly) {
      const only = rule(limits.length ? "THIS TERMINAL & PREVIEW · Tab returns" : "PREVIEW · sample review · Tab returns", w);
      return [only, ...preview].map(line => truncateToWidth(line, w, "…"));
    }
    if (wide) {
      const right = [head, ...preview], height = Math.max(controls.length, right.length);
      for (let row = 0; row < height; row++) lines.push(pad(controls[row] ?? "", controlsWidth) + ` ${PANEL_LINE}│${PANEL_TEXT} ` + (right[row] ?? ""));
    } else {
      lines.push(...controls);
      if (fitsPreview) lines.push("", head, ...preview);
    }
    return lines.map(line => truncateToWidth(line, w, "…"));
  }
}
