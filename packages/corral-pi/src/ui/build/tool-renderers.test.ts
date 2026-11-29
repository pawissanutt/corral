import { expect, test } from "bun:test";
import { stripTerminalSequences, visibleWidth } from "@earendil-works/pi-tui";
import type { BuildPanelState, ChildSnapshot, ExitState, FleetSnapshot } from "../../build/types.ts";
import { agentColor } from "../agent-hues.ts";
import { boardEntry, buildEntryRenderer, exitEntry, finishEntry } from "./build-entries.ts";
import type { BuildCardSource } from "./contract.ts";
import { buildToolRenderers } from "./tool-renderers.ts";

const NOW = 4_000_000;
function child(id: string, state: ChildSnapshot["state"]): ChildSnapshot {
  return {
    id, kind: "slice", call: "call-1", title: `Slice ${id}`, brief: "b", owns: [], after: [], profile: "default", model: "p/m", state,
    createdAt: NOW - 60_000, startedAt: NOW - 50_000, ...(state === "running" ? {} : { endedAt: NOW - 1000 }),
    edits: [], usage: { input: 1, output: 1, turns: 1 }, steers: [], pulse: [], history: "", messages: [],
  };
}

function fakeSource(fleet: () => FleetSnapshot) {
  const watched: string[] = [], opened: string[] = [];
  let released = 0;
  // The cards read only `fleet` and `exit` from the panel state.
  const state = () => ({ fleet: fleet(), exit: { phase: "none" } }) as unknown as BuildPanelState;
  const source: BuildCardSource = {
    state, summary: () => undefined, latestFinish: () => undefined, color: agentColor, now: () => NOW,
    watch(id) { watched.push(id); return () => { released += 1; }; },
    question() {}, exit() {}, plan() {}, openChild(id) { opened.push(id); },
  };
  return { source, watched, opened, released: () => released };
}
function context(args: unknown, state: object = {}, outputPad = 0) {
  return { args, toolCallId: "call-1", invalidate() {}, lastComponent: undefined, state, cwd: "/", executionStarted: true,
    argsComplete: true, isPartial: false, expanded: false, showImages: false, isError: false, durationMs: undefined, outputPad,
    keyText: () => "", keyHint: () => "" } as never;
}
const click = (y: number) => ({ type: "click", button: "left", x: 4, y, shift: false, alt: false, ctrl: false }) as never;

test("renderers exist for exactly the three build tools", () => {
  const source = () => undefined;
  expect(buildToolRenderers("task", source)?.renderCall).toBeDefined();
  expect(buildToolRenderers("task", source)?.renderResult).toBeDefined();
  expect(buildToolRenderers("build_finish", source)?.renderCall).toBeDefined();
  expect(buildToolRenderers("board_plan", source)?.renderResult).toBeDefined();
  // The verification tools and the agent tools are kit rows, not build cards.
  for (const name of ["build_verify", "build_review", "agent_message", "agent_wait", "agent_roster", "read", "bash", "corral_task"]) {
    expect(buildToolRenderers(name, source)).toBeUndefined();
  }
});

test("the task card watches once per tool call and releases once every row settled and the result arrived", () => {
  let children = [child("host-slots", "running"), child("picker-ui", "running")];
  const fake = fakeSource(() => ({ children, mail: [], maxParallel: 3, startedAt: NOW - 60_000 }));
  const renderers = buildToolRenderers("task", () => fake.source)!;
  const args = { agents: children.map(item => ({ id: item.id, title: item.title, brief: "b", owns: [] })) };
  const ctx = context(args);
  for (let index = 0; index < 3; index++) renderers.renderCall!(args, undefined as never, ctx);
  expect(fake.watched).toEqual(["call-1"]);

  const card = renderers.renderCall!(args, undefined as never, ctx);
  const running = stripTerminalSequences(card.render(100).join("\n"));
  expect(running).toContain("picker-ui");
  expect(running).not.toContain("finished");

  children = children.map(item => ({ ...item, state: "done" as const, endedAt: NOW - 1000 }));
  const back = renderers.renderCall!(args, undefined as never, ctx).render(100).map(line => stripTerminalSequences(line));
  // Under the card's bottom border, one line per slice that came back.
  const border = back.findIndex(line => line.includes("╰"));
  expect(back.slice(border + 1).map(line => line.trim().split(" · ")[0])).toEqual(["✓ host-slots finished", "✓ picker-ui finished"]);
  expect(fake.released()).toBe(0);

  const result = { content: [{ type: "text" as const, text: "## host-slots: done" }], details: { children } };
  renderers.renderResult!(result, { expanded: false, isPartial: false }, undefined as never, ctx);
  expect(fake.released()).toBe(1);
  renderers.renderCall!(args, undefined as never, ctx);
  renderers.renderResult!(result, { expanded: false, isPartial: false }, undefined as never, ctx);
  expect(fake.watched).toHaveLength(1);
  expect(fake.released()).toBe(1);
});

test("a result does not release the watch while a row is still live", () => {
  const children = [child("host-slots", "running")];
  const fake = fakeSource(() => ({ children, mail: [], maxParallel: 3 }));
  const renderers = buildToolRenderers("task", () => fake.source)!;
  const args = { agents: [{ id: "host-slots", title: "t", brief: "b", owns: [] }] };
  const ctx = context(args);
  renderers.renderCall!(args, undefined as never, ctx);
  renderers.renderResult!({ content: [], details: {} }, { expanded: false, isPartial: false }, undefined as never, ctx);
  expect(fake.watched).toHaveLength(1);
  expect(fake.released()).toBe(0);
});

test("an exit entry tells the parent which exit the owner chose, where it landed and why it landed over findings", () => {
  const landed: ExitState = { phase: "landed", record: { choice: "land", at: "t", landed: "3f2a9c1e0d", baseBranch: "main", gateAttempt: "G3", overrideReason: "REASON_GIVEN" } };
  const entry = exitEntry({ choice: "land", label: "Land on main", detail: "d" }, landed);
  expect(entry.content).toContain("Land on main");
  expect(entry.content).toContain("3f2a9c1");
  expect(entry.content).toContain("G3");
  expect(entry.content).toContain("REASON_GIVEN");
  const failed = exitEntry({ choice: "land", label: "Land on main", detail: "d" }, { phase: "failed", record: { choice: "land", at: "t" }, detail: "gate_failed: just check" });
  expect(failed.content).toContain("gate_failed: just check");
  expect(failed.display).toBeTrue();
});

test("the task card frames itself, starts in the entries' column and keeps its click rows", () => {
  const children = [child("alpha", "done"), child("beta", "done")];
  const fake = fakeSource(() => ({ children, mail: [], maxParallel: 3, startedAt: NOW - 60_000 }));
  const args = { agents: children.map(item => ({ id: item.id, title: item.title, brief: "b", owns: [] })) };
  // The column where each drawing starts: the cells of inset before its first styled cell.
  const firstColumn = (lines: readonly string[]) => (lines[0] ?? "").search(/[^ ]/);
  const kept: ExitState = { phase: "kept", record: { choice: "keep", at: "t" }, detail: "The worktree and branch are kept." };
  const entries = [
    finishEntry("finish-1"),
    exitEntry({ choice: "keep", label: "Keep on the branch", detail: "d" }, kept),
    boardEntry([{ id: "T-971", title: "Slot manifest", status: "Backlog", phase: "backlog", depends: [], updatedAt: NOW }], false),
  ];
  const renderers = buildToolRenderers("task", () => fake.source)!;
  expect(renderers.renderShell).toBe("self");
  expect(buildToolRenderers("build_finish", () => fake.source)?.renderShell).toBe("self");
  expect(buildToolRenderers("board_plan", () => fake.source)?.renderShell).toBe("self");
  const renderer = buildEntryRenderer(() => fake.source);
  for (const width of [40, 80, 140]) {
    // Pi hands a self-framed tool the full row; the card keeps the output padding free itself, as the entries do.
    const component = renderers.renderCall!(args, undefined as never, context(args, {}, 1));
    const card = component.render(width);
    expect(firstColumn(card)).toBe(1);
    for (const entry of entries) {
      const message = { role: "custom" as const, ...entry, timestamp: NOW };
      const lines = renderer(message, { expanded: false, outputPad: 1 } as never, undefined as never)!.render(width);
      expect(lines.length).toBeGreaterThan(0);
      expect(firstColumn(lines)).toBe(firstColumn(card));
      for (const line of [...lines, ...card]) expect(visibleWidth(line)).toBeLessThanOrEqual(width);
    }
    // A click on a slice row and on a finished line opens that slice; the borders are not targets.
    const text = card.map(line => stripTerminalSequences(line));
    const row = text.findIndex(line => line.includes("alpha") && line.includes("│"));
    const back = text.findIndex(line => line.includes("beta finished"));
    fake.opened.length = 0;
    expect(component.handleMouse?.(click(row))).toEqual({ handled: true });
    expect(component.handleMouse?.(click(back))).toEqual({ handled: true });
    expect(component.handleMouse?.(click(0))).toBeUndefined();
    expect(fake.opened).toEqual(["alpha", "beta"]);
  }
});

test("a pending board plan's Chat card shows the engine's predicted worker and menu", () => {
  const fake = fakeSource(() => ({ children: [], mail: [], maxParallel: 3, startedAt: NOW }));
  const plan = { title: "Plan", why: "", tasks: [{ key: "wrap", title: "Wrap a long question", depends: [], body: "" }] };
  const source: BuildCardSource = { ...fake.source, proposed: () => plan,
    routing: () => ({ routing_labels: [{ label: "general", description: "Ordinary work" }, { label: "ui", description: "Interface work\nUse only when needed" }],
      routes: [{ key: "wrap", route: { state: "resolved", profile: "pi-opus", label: "ui", reason: "matched routing[1]" } }] }) };
  const result = { content: [{ type: "text", text: "The owner will confirm this board plan." }], details: {} };
  const card = buildToolRenderers("board_plan", () => source)!.renderResult!(result as never, {} as never, undefined as never, context(plan));
  const rendered = card.render(100);
  expect(rendered.every(row => !row.includes("\n"))).toBeTrue();
  const shown = stripTerminalSequences(rendered.join("\n"));
  for (const text of ["Predicted worker: pi-opus (routing label: ui) — matched routing[1]", "general — Ordinary work", "ui — Interface work",
    "Use only when needed"]) {
    expect(shown).toContain(text);
  }
});
