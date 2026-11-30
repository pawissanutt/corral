// The proposal reader: a read-only overlay over a proposed board plan, opened from the filing dialog. Its list shows
// the plan's title and rationale and one row per proposed task; Enter opens that task in the shared pager, in full and
// wrapped, with its dependencies and metadata. n/p (or →/←) move between tasks without leaving the task view; Esc goes
// back to the list on the row last read, and Esc again back to the filing decision. Nothing here files, queues or
// discards anything: the dialog's options stay the only way to decide.
import type { ExtensionUIContext } from "@earendil-works/pi-coding-agent";
import {
  matchesKey, truncateToWidth, visibleWidth, wrapTextWithAnsi, type Component, type TuiMouseEvent, type TuiMouseEventResult,
} from "@earendil-works/pi-tui";
import { boardLabel, routeLine } from "../../build/board.ts";
import type { BoardPlan, BoardPlanCheck, BoardPreview, BoardTaskPlan, BoardTaskStatus } from "../../build/types.ts";
import { titledBox } from "../frame.ts";
import { pagerCaps, pagerPosition, pagerTop, PagerView, PAGER_PLACE, type Cap, type CapItem, type PagerLine } from "../pager.ts";
import { plainLabel, PANEL_BLUE, PANEL_MUTED, PANEL_SELECTED, PANEL_TEXT, PANEL_WARNING } from "../panels-view.ts";
import { tagsLabel, wrapMetadata } from "./task-metadata.ts";

export interface PlanReaderData {
  readonly plan: BoardPlan;
  /** The board preview: each key's predicted ID. Absent while it loads or after it failed. */
  readonly preview?: BoardPreview;
  /** Why there is no preview: "loading" or the failure. */
  readonly previewState?: string;
  readonly routing?: BoardPlanCheck;
  /** Tasks already on the board that this session knows, to name existing dependencies. */
  readonly filed?: readonly BoardTaskStatus[];
  /** A filing was sent but its reply never acknowledged: it may already be on the board. */
  readonly unconfirmed?: boolean;
}

/** Share of the terminal's rows the frame may take, as the pager's. */
const SHARE = 0.8;
const BOLD = "\x1b[1m", NORMAL = "\x1b[22m";
const CONTROL = /[\u0000-\u001f\u007f-\u009f]/g;

/** A preview ID that differs from the key; the board's own preview echoes the key, as the engine assigns IDs at filing. */
function predicted(data: PlanReaderData, key: string): string | undefined {
  const id = data.preview?.tasks.find(task => task.key === key)?.id;
  return id !== undefined && id !== key ? id : undefined;
}
/** `export → T-12` while the preview names the ID; the bare key otherwise. */
function identity(data: PlanReaderData, task: BoardTaskPlan): string {
  const id = predicted(data, task.key);
  return boardLabel(task.key) + (id ? ` → ${boardLabel(id)}` : "");
}
function idNote(data: PlanReaderData): string {
  if (data.unconfirmed) return "filing unconfirmed: it may already be filed";
  if (data.preview) return data.preview.tasks.some(task => task.id !== task.key) ? "predicted ID, not filed yet" : "not filed yet: IDs are assigned when filed";
  return data.previewState === "loading" ? "not filed yet: the preview is still being read" : "not filed yet: the preview failed";
}

/** One dependency: a key in this plan is a proposed task (with its predicted ID); anything else is already on the board. */
function dependencyLine(data: PlanReaderData, dep: string): string {
  const inPlan = data.plan.tasks.find(task => task.key === dep);
  if (inPlan) {
    const id = predicted(data, dep);
    return `proposed here · key ${boardLabel(dep)}${id ? ` → predicted ${boardLabel(id)}` : ""} · ${plainLabel(inPlan.title)}`;
  }
  const filed = data.filed?.find(task => task.id === dep);
  return `already filed · ${boardLabel(dep)}${filed ? ` · ${plainLabel(filed.title)} · ${plainLabel(filed.status)}` : ""}`;
}

/** The full task as pager lines: title, dependencies and dependents, identity, metadata, routing and the body, nothing clipped. */
export function readerTaskLines(data: PlanReaderData, index: number): (string | PagerLine)[] {
  const { plan } = data, task = plan.tasks[index];
  if (!task) return [];
  const field = (label: string, value: string): PagerLine => ({ text: `${label.padEnd(12)}${value}`, hanging: 12 });
  const id = predicted(data, task.key);
  const preview = data.preview?.tasks.find(entry => entry.key === task.key);
  const size = preview?.size ?? task.size, difficulty = preview?.difficulty ?? task.difficulty, tags = preview?.tags ?? task.tags;
  const project = preview?.project ?? task.project ?? plan.project;
  const route = data.routing?.routes.find(entry => entry.key === task.key)?.route;
  const dependents = plan.tasks.filter(other => other.depends.includes(task.key));
  const lines: (string | PagerLine)[] = [
    { text: "Title", heading: true }, plainLabel(task.title), "",
    { text: `Depends on (${task.depends.length})`, heading: true },
    ...(task.depends.length ? task.depends.map(dep => ({ text: `• ${dependencyLine(data, dep)}`, hanging: 2 })) : ["none: it can start at once"]), "",
    { text: `Needed by (${dependents.length})`, heading: true },
    ...(dependents.length ? dependents.map(other => ({ text: `• ${identity(data, other)} · ${plainLabel(other.title)}`, hanging: 2 })) : ["no task in this plan"]), "",
    { text: "Proposal", heading: true },
    field("Key", `${boardLabel(task.key)} (proposal key, not a task ID)`),
    field("Task ID", id ? `${boardLabel(id)} (${idNote(data)})` : idNote(data)),
    field("Project", project ? boardLabel(project) : "not set"),
    field("Kind", task.kind == null ? "unset" : boardLabel(task.kind, true)),
    field("Profile", task.profile ? plainLabel(task.profile) : "default"),
    field("Size", size ?? "not set"), field("Difficulty", difficulty ?? "not set"),
    field("Tags", tags?.length ? tagsLabel(tags) : "none"),
    field("Routing", route ? routeLine(route) : "no prediction available"), "",
    { text: "Body", heading: true },
    // The body as filed: indentation and runs of blanks kept; the pager blanks control characters.
    ...(task.body.trim() ? task.body.split(/\r?\n/).map(line => ({ text: line, hanging: /^[ \t]*/.exec(line)![0].replaceAll("\t", "    ").length })) : ["(no body)"]),
  ];
  return lines;
}

/** The list: title, rationale and meta, then one row per task. `rows[i]` is the line of task `i`. */
export function readerListLines(data: PlanReaderData, selected: number, width: number): { readonly lines: string[]; readonly rows: readonly number[] } {
  const { plan } = data, lines: string[] = [], rows: number[] = [];
  // Control characters become blanks; indentation and runs of blanks stay as written.
  const wrap = (text: string, color: string) => text.split(/\r?\n/).flatMap(line => line ? wrapTextWithAnsi(line.replace(CONTROL, " "), width) : [""])
    .forEach(line => lines.push(color + line));
  wrap(plan.title, PANEL_TEXT + BOLD);
  const projects = new Set(plan.tasks.map(task => task.project ?? plan.project).filter(Boolean));
  const meta = [`${plan.tasks.length} ${plan.tasks.length === 1 ? "task" : "tasks"}`,
    projects.size ? `project ${[...projects].map(value => boardLabel(value!)).join(", ")}` : undefined, idNote(data)].filter(Boolean).join(" · ");
  for (const line of wrapMetadata(meta, width)) lines.push(PANEL_MUTED + line);
  lines.push("");
  lines.push(PANEL_TEXT + BOLD + "Why" + NORMAL);
  wrap(plan.why || "(no rationale given)", PANEL_TEXT);
  lines.push("");
  lines.push(PANEL_TEXT + BOLD + "Tasks" + NORMAL + PANEL_MUTED + " · ⏎ reads one in full");
  plan.tasks.forEach((task, index) => {
    rows.push(lines.length);
    const active = index === selected;
    const after = task.depends.length ? ` · after ${task.depends.map(dep => boardLabel(predicted(data, dep) ?? dep)).join(", ")}` : "";
    const text = `${active ? PANEL_BLUE + "▌" : " "}${PANEL_TEXT}${BOLD}${identity(data, task)}${NORMAL}  ${plainLabel(task.title)}${PANEL_MUTED}${after}`;
    const clipped = truncateToWidth(text, width, "…");
    lines.push(active ? PANEL_SELECTED + clipped + " ".repeat(Math.max(0, width - visibleWidth(clipped))) : clipped);
  });
  if (data.previewState && !data.preview && data.previewState !== "loading") {
    lines.push("");
    for (const line of wrapTextWithAnsi(`Preview failed: ${plainLabel(data.previewState)}`, width)) lines.push(PANEL_WARNING + line);
  }
  return { lines, rows };
}

const LIST_CAPS: readonly CapItem[] = [
  { key: "pageDown", cap: "PgUp/PgDn", label: "scroll" }, { key: "down", cap: "↑↓", label: "task" },
  { key: "enter", cap: "⏎", label: "read" }, { key: "escape", cap: "esc", label: "back" },
];
const LIST_HINT = "↑↓ task · PgUp/PgDn Home/End scroll · ⏎ read · esc back";
const DETAIL_CAPS: readonly CapItem[] = [
  { key: "p", cap: "p", label: "prev" }, { key: "n", cap: "n", label: "next" }, { key: "escape", cap: "esc", label: "back" },
];
const DETAIL_HINT = "↑↓ PgUp/PgDn scroll · n/p task · esc back";

export class PlanReaderView implements Component {
  private selected = 0;
  private top = 0;
  private max = 0;
  private page = 1;
  /** Only navigation and Back reveal the selected row; a fresh review opens at the plan's title. */
  private reveal = false;
  private detail: PagerView | undefined;
  private caps: readonly Cap[] = [];
  private height = 0;
  private bodyRows = 0;
  private rows: readonly number[] = [];
  /** Hint rows drawn above the task view's bottom border, and the rows that view was drawn in. */
  private reserve = 0;
  private detailHeight = 0;
  private closed = false;
  constructor(private readonly data: () => PlanReaderData, private readonly terminalRows: () => number,
    private readonly changed: () => void, private readonly done: () => void) {}

  /**
   * When the border cannot hold every key cap, the keys are spelled out in rows of their own above it, so a narrow
   * pane still says how to scroll and move between tasks. Each row carries the box's side borders.
   */
  private hints(items: readonly CapItem[], text: string, width: number): string[] {
    const drawn = pagerCaps(items, width);
    // Every cap kept with its label: the border alone says it. A bare `p n esc` does not.
    if (drawn && drawn.caps.length === items.length && drawn.caps.every((cap, at) => cap.to - cap.from > visibleWidth(items[at]!.cap) + 2)) return [];
    const rows = wrapTextWithAnsi(text, Math.max(1, width - 4)).map(line => PANEL_MUTED + line);
    return titledBox("", rows, width, { tone: "accent" }).slice(1, -1);
  }

  private count(): number { return this.data().plan.tasks.length; }
  /** Opens task `index` in the pager; its own place starts at the top. */
  private open(index: number): void {
    const count = this.count();
    if (!count) return;
    this.selected = Math.max(0, Math.min(count - 1, index));
    const data = this.data(), task = data.plan.tasks[this.selected]!;
    this.detail = new PagerView({
      title: `Task ${this.selected + 1}/${count} · ${identity(data, task)} · ${plainLabel(task.title)}`,
      lines: readerTaskLines(data, this.selected), wrap: true, closeLabel: "back",
      actions: [{ key: "p", label: "prev" }, { key: "n", label: "next" }],
    }, () => this.terminalRows() - Math.ceil(this.reserve / SHARE), this.changed, key => this.leave(key));
    this.changed();
  }
  /** The task view closed: n/p move on, anything else is Back to the list on the same row. */
  private leave(key?: string): void {
    if (key === "n" || key === "p") {
      const next = this.selected + (key === "n" ? 1 : -1);
      // A clicked cap closed the pager: at an end the same task opens again.
      this.open(next >= 0 && next < this.count() ? next : this.selected);
      return;
    }
    this.detail = undefined;
    this.reveal = true;
    this.changed();
  }
  private close(): void {
    if (this.closed) return;
    this.closed = true; this.done();
  }
  render(width: number): string[] {
    if (this.detail) {
      const hints = width < 8 ? [] : this.hints(DETAIL_CAPS, DETAIL_HINT, width);
      this.reserve = hints.length;
      const frame = this.detail.render(width);
      const out = hints.length && frame.length >= 2 ? [...frame.slice(0, -1), ...hints, frame.at(-1)!] : frame;
      this.detailHeight = out.length;
      return out;
    }
    if (width < 8) { this.caps = []; this.height = 0; return []; }
    const inner = width - 4, count = this.count();
    if (this.selected >= count) this.selected = Math.max(0, count - 1);
    const frame = readerListLines(this.data(), this.selected, inner);
    this.rows = frame.rows;
    const total = frame.lines.length;
    const hints = this.hints(LIST_CAPS, LIST_HINT, width);
    const body = Math.max(1, Math.min(Math.max(1, Math.floor(this.terminalRows() * SHARE) - 2 - hints.length), total));
    this.bodyRows = body;
    this.page = Math.max(1, body - 1);
    this.max = Math.max(0, total - body);
    const row = this.rows[this.selected];
    if (this.reveal && row !== undefined) {
      this.reveal = false;
      // The first task shows the rationale above it when it fits; any other selection scrolls just enough.
      if (row < this.top || this.selected === 0) this.top = this.selected === 0 && row < body ? 0 : row;
      else if (row >= this.top + body) this.top = row + 1 - body;
    }
    this.top = Math.max(0, Math.min(this.max, this.top));
    const box = titledBox("", frame.lines.slice(this.top, this.top + body), width, { tone: "accent" });
    box[0] = pagerTop("Proposed plan · read only", pagerPosition(this.top, Math.min(total, this.top + body) - 1, total), width);
    box.splice(box.length - 1, 0, ...hints);
    const drawn = pagerCaps(LIST_CAPS, width);
    this.caps = drawn?.caps ?? [];
    if (drawn) box[box.length - 1] = drawn.line;
    this.height = box.length;
    return box;
  }
  private scroll(to: number): void {
    const next = Math.max(0, Math.min(this.max, to));
    if (next !== this.top) { this.top = next; this.changed(); }
  }
  private select(index: number): void {
    const count = this.count();
    if (!count) return;
    // Up from the first task scrolls back to the rationale above it.
    if (index < 0) { this.scroll(0); return; }
    this.selected = Math.min(count - 1, index);
    this.reveal = true;
    this.changed();
  }
  handleInput(data: string): void {
    if (this.detail) {
      // Next and previous stop at the ends rather than closing the task on screen.
      const step = data === "n" || matchesKey(data, "right") ? 1 : data === "p" || matchesKey(data, "left") ? -1 : 0;
      if (step) {
        const next = this.selected + step;
        if (next >= 0 && next < this.count()) this.open(next);
      } else if (matchesKey(data, "backspace")) this.leave();
      else this.detail.handleInput(data);
      return;
    }
    if (matchesKey(data, "escape") || data === "q") this.close();
    else if (matchesKey(data, "up") || data === "k") this.select(this.selected - 1);
    else if (matchesKey(data, "down") || data === "j") this.select(this.selected + 1);
    else if (matchesKey(data, "enter") || matchesKey(data, "right")) this.open(this.selected);
    else if (matchesKey(data, "pageUp")) this.scroll(this.top - this.page);
    else if (matchesKey(data, "pageDown")) this.scroll(this.top + this.page);
    else if (matchesKey(data, "home")) this.scroll(0);
    else if (matchesKey(data, "end")) this.scroll(this.max);
  }
  handleMouse(event: TuiMouseEvent): TuiMouseEventResult | undefined {
    if (this.detail) {
      // The pager knows its own frame: its bottom border sits below the hint rows drawn here.
      if (event.y === this.detailHeight - 1) return this.detail.handleMouse({ ...event, y: event.y - this.reserve });
      if (event.type !== "wheel" && event.y >= this.detailHeight - 1 - this.reserve) return { handled: true };
      return this.detail.handleMouse(event);
    }
    if (event.type === "wheel") { this.scroll(this.top + (event.wheelDelta ?? 0)); return { handled: true }; }
    if (event.type !== "click" || event.button !== "left") return undefined;
    if (event.y === this.height - 1) {
      const cap = this.caps.find(item => event.x >= item.from && event.x < item.to);
      if (!cap) return undefined;
      if (cap.key === "escape") this.close();
      else if (cap.key === "enter") this.open(this.selected);
      else if (cap.key === "down") this.select(this.selected + 1);
      else this.scroll(this.top + this.page);
      return { handled: true };
    }
    if (event.y < 1 || event.y > this.bodyRows) return undefined;
    const index = this.rows.indexOf(this.top + event.y - 1);
    if (index < 0) return undefined;
    if (index === this.selected) this.open(index); else this.select(index);
    return { handled: true };
  }
  invalidate(): void { this.detail?.invalidate(); }
}

/** Opens the reader over the dialog; resolves when the owner leaves it or `signal` closes it (a stale proposal). */
export async function openPlanReader(ui: ExtensionUIContext, data: () => PlanReaderData, signal?: AbortSignal): Promise<void> {
  if (signal?.aborted) return;
  let close: (() => void) | undefined;
  const abort = () => close?.();
  signal?.addEventListener("abort", abort, { once: true });
  try {
    await ui.custom<void>((tui, _theme, _keys, done) => {
      close = () => done(undefined);
      return new PlanReaderView(data, () => tui.terminal.rows, () => tui.requestRender(), () => done(undefined));
    }, { overlay: true, overlayOptions: PAGER_PLACE });
  } finally {
    signal?.removeEventListener("abort", abort);
  }
}
