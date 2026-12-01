import { expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import * as sdk from "@earendil-works/pi-coding-agent";
import auth from "./fixtures/auth/index.ts";
import { fakeCodexTransport } from "./fixtures/auth/fake-transport.ts";
import { createModelCatalog } from "../src/host/catalog.ts";
import { authContext, restrictProvider } from "../src/host/session.ts";
import { guardedFetch } from "../src/host/restrict.ts";
import { FleetRuntime } from "../src/extensions/fleet/runtime.ts";
import { RetainedChildren } from "../src/host/retained-children.ts";

test("real SDK task explore is read-only and preserves cancelled child transcripts", async () => {
  const cwd = mkdtempSync(join(tmpdir(), "corral-auxiliary-"));
  const originalFetch = globalThis.fetch;
  let fleet: FleetRuntime | undefined;
  try {
    const transport = fakeCodexTransport();
    const network = guardedFetch(transport.send);
    globalThis.fetch = network.fetch;
    const models = await createModelCatalog(auth.credentials(authContext()), { providers: ["openai-codex"] });
    restrictProvider(models, "openai-codex", network.fetch as typeof globalThis.fetch);
    writeFileSync(join(cwd, "source.txt"), "fixture source");
    const settings = { explore: { max_turns: 12, timeout_secs: 30 } };
    const refs: Record<string, unknown>[] = [];
    const retained = new RetainedChildren(cwd);
    const path = (id: string) => join(cwd, "runtime", "auxiliary", `${id}.jsonl`);
    const record = async (payload: Record<string, unknown>) => {
      refs.push(payload);
      return { session_id: payload.request, session_file: path(String(payload.request)) };
    };
    const readRetained = (id: string | undefined) => JSON.parse(readFileSync(join(cwd, "child-records", `${id}.json`), "utf8"));
    const runtime = fleet = new FleetRuntime({ sdk, models, approved: ["openai-codex"], parent: { provider: "openai-codex", model: "gpt-6.1-sol" },
      context: { dir: cwd, session: { worktree: cwd, name: "parent" }, settings: { maxParallel: 3, profiles: [] } },
      agentDir: join(cwd, "agent"), localTools: [], parentLoadout: ["read", "write", "bash", "task"],
      allowedKinds: ["explore"], research: { settings: settings.explore }, record, retained,
      changed() {}, deliverToParent() {},
    });
    const start = (id: string, brief: string) => runtime.start("task", [{ id, kind: "explore", brief, title: brief, owns: [] }]);
    const settled = async (id: string) => {
      const [child] = await runtime.wait([id]);
      if (!child?.sessionId || !child.sessionFile) throw new Error("Missing child transcript reference");
      return child;
    };
    const explore = async (id: string, brief: string) => { await start(id, brief); return settled(id); };
    transport.script([
      { toolCalls: [{ callId: "read", name: "read", arguments: { path: "source.txt" } }] },
      { toolCalls: [{ callId: "write", name: "write", arguments: { path: "bad.txt", content: "bad" } }] },
      { toolCalls: [{ callId: "recurse", name: "task", arguments: { agents: [] } }] },
      { text: "research finished" },
    ]);
    const result = await explore("research", "read source");
    expect(result.report).toBe("research finished");
    const child = readFileSync(result.sessionFile!, "utf8").split("\n").filter(Boolean).map((s) => JSON.parse(s));
    const toolResults = child.filter((e) => e.message?.role === "toolResult").map((e) => e.message);
    expect(toolResults.map((r) => [r.toolName, r.isError])).toEqual([["read", false], ["write", true], ["task", true]]);
    expect(existsSync(join(cwd, "bad.txt"))).toBeFalse();
    expect(child.some((e) => e.message?.role === "assistant" && e.message.usage?.input > 0)).toBeTrue();
    // Regression: tool-only research used all its turns and returned no findings. The final
    // allowed request must instead have no tools, without adding a thirteenth request.
    const beforeResearch = transport.requests;
    settings.explore.max_turns = 2;
    transport.script([
      { toolCalls: [{ callId: "bounded-read", name: "read", arguments: { path: "source.txt" } }] },
      { text: "source.txt:1 contains fixture source; further coverage is incomplete" },
    ]);
    const bounded = await explore("bounded", "Find the source and report evidence");
    expect(transport.requests - beforeResearch).toBe(2);
    const boundedChild = readFileSync(bounded.sessionFile!, "utf8").split("\n").filter(Boolean).map(s => JSON.parse(s));
    expect(boundedChild.flatMap(entry => entry.message?.toolsRemoved ?? []).map(tool => tool.name)).toContain("read");
    expect(bounded.report).toContain("source.txt:1");
    expect(bounded.researchReport).toMatchObject({ status: "partial", stopReason: "turn_limit" });
    transport.script([{ text: "source.txt:1 already answers the narrow question" }]);
    const early = await explore("early", "Answer from supplied context");
    expect(early.researchReport).toMatchObject({ status: "completed", stopReason: "completed" });
    // A provider that ignores tool removal still cannot execute tools or spend another turn.
    transport.script([
      { toolCalls: [{ callId: "evidence", name: "read", arguments: { path: "source.txt" } }] },
      { toolCalls: [{ callId: "ignored-removal", name: "read", arguments: { path: "missing.txt" } }] },
    ]);
    const beforeFallback = transport.requests;
    const fallback = await explore("fallback", "Research source");
    expect(transport.requests - beforeFallback).toBe(2);
    expect(fallback.researchReport).toMatchObject({ status: "partial", stopReason: "turn_limit" });
    expect(fallback.report).toContain("fixture source");
    expect(fallback.report).toContain("source.txt");
    expect(refs.find(record => record.request === fallback.sessionId && record.action === "finish")?.outcome).toBe("uncertain");
    // Time-reserve synthesis is also a single final request, even before the turn ceiling.
    settings.explore.max_turns = 12;
    settings.explore.timeout_secs = 4;
    transport.script([{ toolCalls: [{ callId: "reserve", name: "read", arguments: { path: "source.txt" } }] }]);
    const beforeReserve = transport.requests;
    const reserved = await explore("reserve", "Answer from supplied context");
    expect(transport.requests - beforeReserve).toBe(1);
    expect(reserved.researchReport?.stopReason).toBe("time_reserve");
    settings.explore.timeout_secs = 30;
    // Interrupt an actual research stream: no tool-free synthesis may follow the cancellation.
    transport.script([{ text: "held research" }]);
    transport.holdNext();
    const researchHeld = transport.whenHeld();
    const beforeCancel = transport.requests;
    await start("cancelled", "Research source");
    await researchHeld;
    expect(runtime.cancel("cancelled")).toBe(true);
    const research = await settled("cancelled");
    expect(research.researchReport).toMatchObject({ status: "failed", stopReason: "cancelled" });
    expect(readRetained(research.id)).toMatchObject({ session_file: `runtime/auxiliary/${research.sessionId}.jsonl`,
      detail: { id: research.id, kind: "explore", state: "cancelled" } });
    expect(transport.requests - beforeCancel).toBe(1);
  } finally { await fleet?.close(); globalThis.fetch = originalFetch; rmSync(cwd, { recursive: true, force: true }); }
}, 30_000);
