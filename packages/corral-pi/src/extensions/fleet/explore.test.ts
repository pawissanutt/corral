import { expect, jest, test } from "bun:test";
import type * as Sdk from "@earendil-works/pi-coding-agent";
import type { ModelRuntime } from "@earendil-works/pi-coding-agent";
import { workspaceSettings } from "../../host/config.ts";
import { ExploreSettingsSchema } from "../subagent/settings.ts";
import type { ChildHandle, ChildHooks } from "./child.ts";
import { FleetRuntime } from "./runtime.ts";
import { fleetTools } from "./tools.ts";

type Result = Awaited<ChildHandle["done"]>;
const context = undefined as never;
function fixture(execute: (id: string, hooks: ChildHooks, signal: AbortSignal) => Promise<Result>, timeoutSecs = 30) {
  const { guidance } = workspaceSettings("/repo", "worker", undefined, { explore: { max_turns: 12, timeout_secs: timeoutSecs } });
  const records: Record<string, unknown>[] = [];
  const calls: string[] = [];
  const runtime = new FleetRuntime({ sdk: {} as typeof Sdk, models: { getModel: () => ({}) } as unknown as ModelRuntime,
    approved: ["openai-codex"], parent: { provider: "openai-codex", model: "normal" }, agentDir: "/unused", localTools: [],
    context: { dir: "/private", session: { worktree: "/repo", name: "parent" }, settings: { maxParallel: 1, profiles: [] } },
    allowedKinds: ["explore"], research: { settings: ExploreSettingsSchema.parse(guidance.settings.subagents) }, requireTaskProfile: true,
    changed() {}, deliverToParent() {},
    async record(payload) {
      records.push(payload);
      return { session_file: `/private/${payload.request}.jsonl`, session_id: payload.request };
    },
    runner: { run(spec, _model, hooks, signal) {
      calls.push(spec.id);
      return { done: execute(spec.id, hooks, signal), usage: () => ({ input: 1, output: 2, turns: 1 }),
        async steer() {}, async setModel() { return "applied"; } };
    } },
  });
  const tools = fleetTools(runtime, ["explore"]);
  const executeTool = (name: string, params: unknown) => tools.find(tool => tool.name === name)!.execute(name, params, undefined, undefined, context);
  return { runtime, calls, records,
    task: (...ids: string[]) => executeTool("task", { agents: ids.map(id => ({ id, kind: "explore", title: id,
      brief: "Find official docs", owns: [], profile: "default", focus: "docs", effort: "quick" })) }),
    wait: (id: string) => executeTool("agent_wait", { ids: [id] }),
    cancel: (id: string) => executeTool("agent_cancel", { id }),
  };
}
function cancelled(signal: AbortSignal): Promise<Result> {
  return new Promise(resolve => signal.addEventListener("abort", () => resolve({ report: "" }), { once: true }));
}

test("task explore queues at the parent cap and agent_wait returns bounded findings, not child activity", async () => {
  const started = Promise.withResolvers<ChildHooks>(), next = Promise.withResolvers<void>(), first = Promise.withResolvers<Result>();
  const fx = fixture((id, hooks, signal) => {
    if (id !== "one") { next.resolve(); return cancelled(signal); }
    hooks.onEvent({ type: "tool", id: "read", name: "read", phase: "completed", text: "PRIVATE_TOOL_OUTPUT" });
    started.resolve(hooks);
    return first.promise;
  });
  try {
    await fx.task("one", "two");
    const hooks = await started.promise;
    expect(hooks.execution).toMatchObject({ maxTurns: 4, research: { profile: "docs", effort: "quick" } });
    expect(fx.calls).toEqual(["one"]);
    expect(fx.runtime.snapshot().children.map(child => child.state)).toEqual(["running", "queued"]);
    await expect(hooks.message("parent", "Unsettled findings")).rejects.toThrow("not agent_message");
    const waiting = fx.wait("one");
    const depth = { turns: 1, toolCalls: 1, resultBytes: 1024 };
    first.resolve({ report: "e".repeat(32769), researchReport: { status: "partial", stopReason: "turn_limit", depth } });
    const result = await waiting;
    await next.promise;
    expect(fx.calls).toEqual(["one", "two"]);
    expect(result.details).toMatchObject({ children: [{ messages: [], truncated: true, researchReport: { depth } }] });
    const text = result.content.find(block => block.type === "text")?.text;
    expect(text).toContain("Research partial; stop: turn_limit.\nDepth: 1 turns, 1 tool calls, 1 KB");
    expect(text).toContain(`Transcript: ${hooks.execution?.sessionFile}\nFindings truncated`);
    expect(JSON.stringify(result)).not.toContain("PRIVATE_TOOL_OUTPUT");
    expect(JSON.stringify(result)).not.toContain("e".repeat(32769));
    expect(fx.runtime.snapshot().children[0]?.messages[0]?.text).toBe("PRIVATE_TOOL_OUTPUT");
  } finally { first.resolve({ report: "" }); await fx.runtime.close(); }
});

test("queued task explore cancellation settles without a started record or a provider call", async () => {
  const started = Promise.withResolvers<void>();
  const fx = fixture((_id, _hooks, signal) => { started.resolve(); return cancelled(signal); });
  try {
    await fx.task("one", "two");
    await started.promise;
    expect((await fx.cancel("two")).details).toMatchObject({ cancelled: true });
    const [, queued] = fx.runtime.snapshot().children;
    expect(queued).toMatchObject({ state: "cancelled", researchReport: { status: "failed", stopReason: "cancelled" } });
    expect(fx.calls).toEqual(["one"]);
    expect(fx.records.filter(record => record.request === queued?.sessionId).map(record => [record.action, record.outcome])).toEqual([
      ["prepare", undefined], ["finish", "not_started"],
    ]);
  } finally { await fx.runtime.close(); }
});

test("task explore timeout cancels the runner and records uncertain spend exactly once", async () => {
  jest.useFakeTimers();
  const started = Promise.withResolvers<void>();
  const fx = fixture((_id, _hooks, signal) => { started.resolve(); return cancelled(signal); }, 1);
  try {
    await fx.task("timed");
    await started.promise;
    const waiting = fx.wait("timed");
    jest.advanceTimersByTime(1000);
    expect((await waiting).details).toMatchObject({ children: [{ state: "cancelled", researchReport: { status: "failed", stopReason: "timeout" } }] });
    expect(fx.records.map(record => [record.usage_kind, record.action, record.outcome])).toEqual([
      ["explore", "prepare", undefined], ["explore", "started", undefined], ["explore", "finish", "uncertain"],
    ]);
  } finally { await fx.runtime.close(); jest.useRealTimers(); }
});
