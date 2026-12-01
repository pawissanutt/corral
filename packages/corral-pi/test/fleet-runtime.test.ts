import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Type } from "typebox";
import type * as Sdk from "@earendil-works/pi-coding-agent";
import type { ExtensionAPI, ModelRuntime, ToolDefinition } from "@earendil-works/pi-coding-agent";
import type { BuildContext, BuildProfile, ChildKind, ChildSpec } from "../src/build/types.ts";
import { fleetTools } from "../src/extensions/fleet/tools.ts";
import { FleetRuntime } from "../src/extensions/fleet/runtime.ts";
import { createSdkRunner, type ChildHandle, type ChildHooks, type ChildRunner } from "../src/extensions/fleet/child.ts";
import { resolveModel, resolveProfiles } from "../src/extensions/fleet/profiles.ts";

class FakeRunner implements ChildRunner {
  readonly order: string[] = [];
  readonly children = new Map<string, { hooks: ChildHooks; signal: AbortSignal; finish: (result: { report: string; failed?: string }) => void; steers: string[]; models: string[] }>();
  active = 0;
  peak = 0;
  finishOnAbort = true;
  run(spec: ChildSpec, _model: unknown, hooks: ChildHooks, signal: AbortSignal): ChildHandle {
    this.order.push(spec.id); this.active++; this.peak = Math.max(this.peak, this.active);
    const done = Promise.withResolvers<{ report: string; failed?: string }>();
    const steers: string[] = [];
    const models: string[] = [];
    let ended = false;
    const finish = (result: { report: string; failed?: string }) => {
      if (ended) return;
      ended = true; this.active--; done.resolve(result);
    };
    this.children.set(spec.id, { hooks, signal, finish, steers, models });
    signal.addEventListener("abort", () => { if (this.finishOnAbort) finish({ report: "cancelled", failed: "cancelled" }); }, { once: true });
    if (signal.aborted && this.finishOnAbort) finish({ report: "cancelled", failed: "cancelled" });
    return { done: done.promise, usage: () => ({ input: ended ? 100 : 10, output: ended ? 200 : 20, turns: 1 }),
      async steer(text) { steers.push(text); }, async setModel(provider, model) { models.push(`${provider}/${model}`); return "deferred"; } };
  }
  finish(id: string, failed?: string): void { this.children.get(id)!.finish({ report: `Report from ${id}`, failed }); }
}
const spec = (id: string, overrides: Partial<ChildSpec> = {}): ChildSpec => ({ id, title: id, brief: `Implement ${id}`, owns: ["src"], ...overrides });
function fixture(maxParallel = 2, profiles: BuildProfile[] = []) {
  const runner = new FakeRunner();
  let now = 1000;
  let notifications = 0;
  const delivered: string[] = [];
  const context: BuildContext = { dir: "/data/build/test", corral: "corral", settings: { maxParallel, exitPolicy: "none", profiles },
    session: { version: 1, id: "B-test", name: "test", created: "", updated: "", repoRoot: "/repo", worktree: "/repo/.worktrees/build-test", branch: "build/test", base: null, here: false } };
  const runtime = new FleetRuntime({ sdk: {} as typeof Sdk, models: { getModels: () => [] } as unknown as ModelRuntime,
    approved: ["approved"], parent: { provider: "approved", model: "parent", effort: "high" }, context, agentDir: "/data/agent", localTools: [],
    runner, deliverToParent(text) { delivered.push(text); }, now: () => now, changed: () => { notifications++; } });
  return { runtime, runner, context, delivered, advance(ms: number) { now += ms; }, notifications: () => notifications };
}
async function flush(): Promise<void> { for (let i = 0; i < 8; i++) await Promise.resolve(); }

describe("FleetRuntime", () => {
  test("enforces the parallel cap and FIFO order across calls", async () => {
    const { runtime, runner } = fixture(2);
    const first = runtime.start("one", [spec("a"), spec("b"), spec("c")]);
    const second = runtime.start("two", [spec("d"), spec("e")]);
    expect(runner.order).toEqual(["a", "b"]);
    runner.finish("b"); await flush();
    expect(runner.order).toEqual(["a", "b", "c"]);
    runner.finish("a"); await flush();
    expect(runner.order).toEqual(["a", "b", "c", "d"]);
    runner.finish("c"); await flush(); runner.finish("d"); await flush(); runner.finish("e");
    await Promise.all([first, second]);
    expect(runner.peak).toBe(2);
    await runtime.close();
  });

  test("holds dependencies until done and cancels dependents on failure", async () => {
    const { runtime, runner } = fixture(3);
    const success = runtime.start("success", [spec("dependent", { after: ["root"] }), spec("root")]);
    expect(runner.order).toEqual(["root"]);
    runner.finish("root"); await flush();
    expect(runner.order).toEqual(["root", "dependent"]);
    runner.finish("dependent"); await success;
    const failure = runtime.start("failure", [spec("blocked", { after: ["broken"] }), spec("broken")]);
    runner.finish("broken", "provider failed");
    await failure;
    const children = await runtime.wait(["blocked", "broken"]);
    expect(children[0]!.state).toBe("cancelled");
    expect(children[0]!.error).toContain("broken");
    expect(runner.order).not.toContain("blocked");
    await runtime.close();
  });

  test("cancels one child without stopping another and rejects finished steering", async () => {
    const { runtime, runner } = fixture();
    const work = runtime.start("call", [spec("a"), spec("b")]);
    expect(await runtime.steer("b", "Keep the API")).toBe(true);
    expect(runner.children.get("b")!.steers).toEqual(["Keep the API"]);
    expect(runtime.cancel("a")).toBe(true);
    expect(runner.children.get("a")!.signal.aborted).toBe(true);
    expect(runner.children.get("b")!.signal.aborted).toBe(false);
    expect(runtime.snapshot().children.find(child => child.id === "b")!.state).toBe("running");
    runner.finish("b"); await work;
    await runtime.wait(["a", "b"]);
    expect(await runtime.steer("b", "too late")).toBe(false);
    expect(runtime.cancel("b")).toBe(false);
    expect(runtime.snapshot().children[1]!.steers).toEqual(["Keep the API"]);
    await runtime.close();
  });

  test("normalizes edits, flags ownership boundaries and deduplicates paths", async () => {
    const { runtime, runner, context, advance } = fixture();
    const work = runtime.start("call", [spec("a", { owns: ["src/../src/owned"] }), spec("b", { owns: [] })]);
    const hooks = runner.children.get("a")!.hooks;
    hooks.onToolStart("edit", { path: "src/owned/a.ts" });
    hooks.onToolStart("write", { path: "src/owned-other/a.ts" });
    advance(10);
    hooks.onToolStart("write", { path: `${context.session.worktree}/src/owned/./a.ts` });
    runner.children.get("b")!.hooks.onToolStart("write", { path: "elsewhere.ts" });
    const snapshot = runtime.snapshot();
    expect(snapshot.children[0]!.owns).toEqual(["src/owned"]);
    expect(snapshot.children[0]!.edits).toEqual([{ path: "src/owned-other/a.ts", outside: true, at: 1000 }, { path: "src/owned/a.ts", outside: false, at: 1010 }]);
    expect(snapshot.children[1]!.edits[0]!.outside).toBe(false);
    expect(Object.isFrozen(snapshot.children[0]!.edits[0])).toBe(true);
    runner.finish("a"); runner.finish("b"); await work; await runtime.close();
  });

  test("asks the owner then resumes on answer", async () => {
    const { runtime, runner } = fixture();
    const work = runtime.start("call", [spec("a")]);
    const response = runner.children.get("a")!.hooks.ask({ question: "Which API?", options: [{ label: "one" }, { label: "two" }], askedAt: 1000 });
    expect(runtime.snapshot().children[0]!.state).toBe("needs");
    expect(runtime.snapshot().children[0]!.question?.question).toBe("Which API?");
    expect(runtime.answer("a", "two")).toBe(true);
    expect(await response).toBe("two");
    expect(runtime.snapshot().children[0]!.state).toBe("running");
    expect(runtime.snapshot().children[0]!.question).toBeUndefined();
    expect(runtime.answer("a", "again")).toBe(false);
    runner.finish("a"); await work; await runtime.close();
  });

  test("refuses invalid batches before any child starts or id is reserved", async () => {
    const { runtime, runner } = fixture();
    await expect(runtime.start("dup", [spec("a"), spec("a")])).rejects.toThrow("Duplicate");
    await expect(runtime.start("cycle", [spec("a", { after: ["b"] }), spec("b", { after: ["a"] })])).rejects.toThrow("cycle");
    await expect(runtime.start("unknown", [spec("a", { after: ["missing"] })])).rejects.toThrow("missing");
    expect(runner.order).toEqual([]);
    expect(runtime.snapshot().children).toEqual([]);
    const work = runtime.start("valid", [spec("a")]);
    await expect(runtime.start("reused", [spec("b"), spec("a")])).rejects.toThrow("Duplicate");
    expect(runner.order).toEqual(["a"]);
    runner.finish("a"); await work; await runtime.close();
  });

  test("refuses unapproved model providers and applies deferred models on a turn", async () => {
    const { runtime, runner } = fixture();
    const work = runtime.start("call", [spec("a")]);
    expect(() => runtime.setModel("a", "unapproved/model")).toThrow("not approved");
    expect(() => runtime.setModel("a", "missing-profile")).toThrow("Unknown child profile");
    runtime.setModel("a", "approved/other"); await flush();
    expect(runtime.snapshot().children[0]!.pendingModel).toBe("approved/other");
    runner.children.get("a")!.hooks.onTurn();
    expect(runtime.snapshot().children[0]!.model).toBe("approved/other");
    expect(runtime.snapshot().children[0]!.pendingModel).toBeUndefined();
    runner.finish("a"); await work; await runtime.close();
  });

  test("aborting a task call leaves its registered children running or queued", async () => {
    const { runtime, runner } = fixture(2);
    const controller = new AbortController();
    const children = await runtime.start("first", [spec("a"), spec("b"), spec("c")], controller.signal);
    controller.abort();
    expect(children.map(child => child.state)).toEqual(["running", "running", "queued"]);
    expect(runtime.snapshot().children.map(child => child.state)).toEqual(["running", "running", "queued"]);
    expect(runner.children.get("a")!.signal.aborted).toBe(false);
    await runtime.close();
  });

  test("caps pulse buckets and messages, preserves historical state and immutable copies", async () => {
    const { runtime, runner, advance, notifications } = fixture(1);
    const work = runtime.start("call", [spec("a"), spec("b")]);
    const hooks = runner.children.get("a")!.hooks;
    for (let i = 0; i < 10; i++) hooks.onToolStart("read", { path: "src/a" });
    expect(runtime.snapshot().children[0]!.pulse).toEqual([7]);
    advance(10000);
    const question = hooks.ask({ question: "Continue?", options: [{ label: "yes" }, { label: "no" }], askedAt: 11000 });
    expect(runtime.snapshot().children[0]!.history).toBe("rrn");
    runtime.answer("a", "yes"); await question;
    for (let i = 0; i < 100; i++) hooks.onEvent({ type: "tool", id: String(i), name: "read", phase: "completed", text: "x".repeat(5000) });
    const before = runtime.snapshot();
    expect(before.children[0]!.messages.length).toBeLessThanOrEqual(64);
    expect(before.children[0]!.messages.every(item => item.text.length <= 4096)).toBe(true);
    expect(before.children[0]!.messages.reduce((sum, item) => sum + item.text.length + (item.tool?.length ?? 0), 0)).toBeLessThanOrEqual(32768);
    expect(notifications()).toBeGreaterThan(100);
    advance(5000 * 500); hooks.onToolStart("read", {});
    expect(runtime.snapshot().children[0]!.pulse.length).toBe(120);
    expect(runtime.snapshot().children[0]!.history.length).toBe(240);
    expect(before.children[0]!.pulse).toEqual([7, 0, 0]);
    runner.children.get("a")!.finish({ report: "x".repeat(40000) }); await flush(); runner.finish("b");
    await work;
    const children = await runtime.wait(["a", "b"]);
    expect(children[0]!.report?.length).toBe(32768);
    await runtime.close();
  });
});

test("default uses the parent launch or the configured child; raw models are refused", () => {
  const settings = { profiles: [{ name: "fast", model: "approved/family/model", effort: "low" }] };
  const parent = { provider: "approved", model: "parent", effort: "high" };
  const profiles = resolveProfiles(settings, parent);
  expect(profiles.map(profile => profile.name)).toEqual(["default", "fast"]);
  expect(resolveModel(undefined, profiles, ["approved"])).toEqual({ profile: "default", ...parent });
  expect(() => resolveModel("approved/family/model", profiles, ["approved"])).toThrow("Use a child profile from this session's list, not a provider/model");
  const configured = resolveProfiles({ ...settings, defaultChild: "fast" }, parent);
  expect(resolveModel("default", configured, ["approved"])).toMatchObject({ provider: "approved", model: "family/model", effort: "low" });
});

type GuardEvent = { toolName: string; input: Record<string, unknown>; parentToolCallId?: string };
type Guard = (event: GuardEvent) => { block: boolean; reason: string } | undefined;

/** Capture the actual child extension guard without a provider or real SDK session. */
async function childGuard(kind: ChildKind = "slice"): Promise<Guard> {
  const dir = mkdtempSync(join(tmpdir(), "fleet-guard-"));
  let guard: Guard | undefined;
  const { context, runtime } = fixture();
  const fakeSdk = {
    CURRENT_SESSION_VERSION: 3,
    SettingsManager: { inMemory: () => ({}) },
    SessionManager: { open: () => ({}) },
    async createAgentSessionServices(options: { resourceLoaderOptions: { extensionFactories: ((api: ExtensionAPI) => void)[] } }) {
      const api = { registerTool() {}, on(name: string, handler: unknown) { if (name === "tool_call") guard = handler as Guard; } };
      for (const extension of options.resourceLoaderOptions.extensionFactories) extension(api as unknown as ExtensionAPI);
      return {};
    },
    async createAgentSessionFromServices() {
      return { session: { messages: [], agent: { streamFunction() { throw new Error("Guard tests never contact a model"); } },
        subscribe: () => () => {}, async bindExtensions() {}, async prompt() {},
        getLastAssistantText: () => "", getSessionStats: () => ({ tokens: { input: 0, output: 0 }, cost: 0 }),
        getContextUsage: () => undefined, dispose() {} } };
    },
  } as unknown as typeof Sdk;
  const localTools: ToolDefinition[] = ["job_start", "shell_command"].map(name => ({
    name, label: name, description: "Run a command", parameters: Type.Object({ command: Type.String() }),
    async execute() { throw new Error("Guard tests never execute tools"); },
  }));
  try {
    const runner = createSdkRunner({ sdk: fakeSdk, models: { getModel: () => ({}) } as unknown as ModelRuntime,
      context: { ...context, dir }, agentDir: dir, localTools, parentLoadout: ["read", "grep", "find"],
      shellRefusal: command => command.includes(".corral") ? "Reserved .corral path" : undefined });
    const handle = runner.run(spec("guard", { kind }), { profile: "default", provider: "approved", model: "parent" },
      { onEvent() {}, onToolStart() {}, onTurn() {}, async ask() { return ""; },
        openingPrompt: () => "", roster: () => "", message: (to, text, options) => runtime.message("parent", to, text, options), reviewVerdict() {} }, new AbortController().signal);
    const result = await handle.done;
    expect(result.failed).toBeUndefined();
    expect(guard).toBeDefined();
    return guard!;
  } finally { await runtime.close(); rmSync(dir, { recursive: true, force: true }); }
}

test("child shell checks cover background jobs and other command tools", async () => {
  const guard = await childGuard();
  for (const toolName of ["bash", "job_start", "shell_command"]) {
    expect(guard({ toolName, input: { command: "git reset --hard" } })?.block).toBe(true);
    expect(guard({ toolName, input: { command: "printf bad > .corral/state" } })?.reason).toBe("Reserved .corral path");
    expect(guard({ toolName, input: { command: "git status --short" } })).toBeUndefined();
  }
});

test("child Git guard allows only read-only commands and listing forms", async () => {
  const guard = await childGuard();
  const allowed = ["status --short", "diff -- src", "log -3", "show HEAD", "blame src/a.ts", "grep pattern", "ls-files", "rev-parse HEAD", "cat-file -p HEAD",
    "branch", "branch --list feature", "branch -av", "tag", "tag --list v*", "remote", "remote -v", "remote show -n origin", "stash list", "worktree list --porcelain",
    "config --get user.name", "config --list"];
  for (const command of allowed) expect(guard({ toolName: "bash", input: { command: `git ${command}` } })).toBeUndefined();
  const refused = ["clean -fd", "restore .", "apply patch", "add .", "update-ref refs/heads/main HEAD", "checkout -- src/a.ts", "stash", "stash pop",
    "commit", "push", "fetch", "branch feature", "branch -d feature", "branch --list --delete feature", "tag v1", "tag -d v1", "tag --list --delete v1",
    "remote add origin url", "remote update", "remote show origin", "worktree add ../other", "config user.name x", "config --get --unset user.name",
    "config --list --edit", "diff --output=out", "log --output out", "cat-file --filters HEAD:src/a", "grep --open-files-in-pager pattern"];
  for (const command of refused) expect(guard({ toolName: "bash", input: { command: `git ${command}` } })?.reason).toBe("Build children cannot run Git write commands");
});

test("child Git guard retains quoted global-option values and checks compound commands", async () => {
  const guard = await childGuard();
  for (const command of [
    'git -C "/work/my repo" reset --hard', "git -C '/work/my repo' reset --hard", "git -C /work/my\\ repo reset --hard",
    'git --work-tree="/work/my repo" --git-dir "/work/my repo/.git" reset --hard',
    'git -c "core.quotePath=false" --namespace="my space" reset --hard',
    "git status && git clean -fd", "git status || git reset --hard", "git status; git add .", "git status | git apply",
    "git status\ngit restore .", "(git reset --hard)", "echo $(git reset --hard)", 'echo "$(git reset --hard)"',
    'git -C "/work/my repo reset --hard', "git status && git 'unterminated",
  ]) expect(guard({ toolName: "bash", input: { command } })?.block).toBe(true);
  for (const command of ['git -C "/work/my repo" status', "git -C '/work/my repo' diff", "git -C /work/my\\ repo log",
    'git --git-dir="/work/my repo/.git" --work-tree "/work/my repo" status', 'git -c "core.quotePath=false" --namespace "my space" log',
    "git status && git diff; git log | cat", 'echo "$(git -C "/work/my repo" status)"', "git grep git", "git log --grep git"]) {
    expect(guard({ toolName: "bash", input: { command } })).toBeUndefined();
  }
});

test("explore children cannot edit, write, run shell commands, or delegate", async () => {
  const guard = await childGuard("explore");
  for (const toolName of ["edit", "write", "bash", "task", "agent_wait", "agent_cancel", "agent_message", "agent_roster", "ls"]) {
    expect(guard({ toolName, input: { path: "src/file.ts", command: "git status" } })?.block).toBe(true);
  }
  for (const toolName of ["read", "grep", "find"]) {
    expect(guard({ toolName, input: {} })).toBeUndefined();
  }
});

test("review children admit only complete read-only Git commands", async () => {
  const guard = await childGuard("review");
  for (const command of ["git status --short", 'git -C "/work/my repo" diff -- src', "git log -3 && git show HEAD"]) {
    expect(guard({ toolName: "bash", input: { command } })).toBeUndefined();
  }
  for (const command of ["cat src/a", "git status && touch file", "git diff > git status", "git reset --hard", "git status; echo hi",
    "git log $(git status)", "git diff --output=out", "git -c core.pager=evil --paginate log"]) {
    expect(guard({ toolName: "bash", input: { command } })?.block).toBe(true);
  }
  for (const toolName of ["edit", "write", "job_start", "task", "agent_wait", "agent_cancel"]) {
    expect(guard({ toolName, input: { path: "src/a", command: "git status" } })?.block).toBe(true);
  }
  expect(guard({ toolName: "review_verdict", input: {} })).toBeUndefined();
});

test("agent_wait collects a cancelled child's final report and usage without an owner error", async () => {
  const { runtime, runner } = fixture(2);
  runner.finishOnAbort = false;
  await runtime.start("cancelled-call", [spec("stopping")]);
  await runtime.start("other-call", [spec("other")]);
  let returned = false;
  const collected = runtime.wait(["stopping"]).then(children => { returned = true; return children; });
  try {
    expect(runtime.cancel("stopping")).toBe(true);
    expect(runner.children.get("stopping")!.signal.aborted).toBe(true);
    expect(runtime.snapshot().children[0]!.state).toBe("stopping");
    expect(runtime.snapshot().children[0]!.error).toBeUndefined();
    await flush();
    expect(returned).toBe(false);
    expect(runner.children.get("other")!.signal.aborted).toBe(false);
    runner.children.get("stopping")!.finish({ report: "Final cleanup report", failed: "aborted" });
    const [stopped] = await collected;
    expect(stopped!.state).toBe("cancelled");
    expect(stopped!.error).toBeUndefined();
    expect(stopped!.report).toBe("Final cleanup report");
    expect(stopped!.usage).toEqual({ input: 100, output: 200, turns: 1 });
  } finally { runner.finish("stopping"); runner.finish("other"); await collected; await runtime.close(); }
});

test("Build task snapshots the selected role, batch context, brief and acceptance", async () => {
  const profile = { name: "special", model: "approved/special", role: "Report evidence" };
  const { runtime } = fixture(2, [profile]);
  const task = fleetTools(runtime, undefined, undefined, "build", true).find(t => t.name === "task")!;
  try {
    await task.execute("batch", { context: "Shared constraints", agents: [
      spec("a", { profile: "special", accept: "Show result" }), spec("b", { owns: ["tests"] }),
    ] }, undefined, undefined, {} as never);
    profile.role = "new role";
    const [a, b] = runtime.snapshot().children;
    for (const text of ["Report evidence", "Shared constraints", "Implement a", "Show result"]) expect(a!.brief).toContain(text);
    expect(b!.brief).toContain("Shared constraints"); expect(b!.brief).not.toContain("Report evidence");
    await task.execute("legacy", { agents: [spec("legacy", { kind: "explore", owns: [] })] }, undefined, undefined, {} as never);
    expect(runtime.snapshot().children[2]!.brief).toBe("Implement legacy");
  } finally { await runtime.close(); }
});

test("Build rejects invalid assignments and proactive writer collisions before recording any sibling", async () => {
  const { runtime, notifications, runner, context } = fixture(2, [{ name: "invalid", model: "approved/m", role: "x".repeat(2001) }]);
  const start = (last: Partial<ChildSpec>, context?: string) => runtime.start("batch", [spec("a"), spec("b", { owns: ["other"], ...last })],
    undefined, undefined, { proactive: true, context });
  try {
    await expect(start({}, "x".repeat(8193))).rejects.toThrow(/context/i);
    await expect(start({ accept: "x".repeat(2001) })).rejects.toThrow(/acceptance/i);
    await expect(start({ profile: "invalid" })).rejects.toThrow(/role/i);
    await expect(start({ brief: "x".repeat(32768) }, "goal")).rejects.toThrow(/combined/i);
    await expect(start({ owns: [join(context.session.worktree, "other")] })).rejects.toThrow(/repository-relative/);
    await expect(start({ owns: ["test/../src/nested.ts"] })).rejects.toThrow(/conflict/i);
    expect(runtime.snapshot().children).toHaveLength(0); expect(runner.order).toEqual([]); expect(notifications()).toBe(0);
  } finally { await runtime.close(); }
});

test("wait any consumes ties (including failure) and releases the remaining child for delivery", async () => {
  const { runtime, runner, delivered } = fixture(3);
  try {
    const ids = ["a", "b", "c"];
    await runtime.start("batch", ids.map(id => spec(id)));
    const first = runtime.wait(ids, undefined, "any");
    const overlapping = runtime.wait(["a", "b"], undefined, "any");
    runner.finish("a"); runner.finish("b", "provider failed");
    const reports = [...await first, ...await overlapping];
    expect(reports.map(c => [c.id, c.state])).toEqual([["a", "done"], ["b", "failed"]]);
    expect(await runtime.wait(["a", "b"], undefined, "any")).toEqual([]);
    runner.finish("c"); await flush();
    expect(delivered).toHaveLength(1); expect(delivered[0]).toContain("Report from c");
    expect(await runtime.wait(ids, undefined, "any")).toEqual([]);
  } finally { await runtime.close(); }
});

test("interrupted wait any returns no live snapshots and leaves later report delivery intact", async () => {
  const { runtime, runner, delivered } = fixture();
  try {
    await runtime.start("batch", [spec("a")]);
    const stop = new AbortController();
    const waiting = runtime.wait(["a"], stop.signal, "any"); stop.abort();
    expect(await waiting).toEqual([]);
    expect(runner.children.get("a")!.signal.aborted).toBe(false);
    runner.finish("a"); await flush(); expect(delivered).toHaveLength(1);
  } finally { await runtime.close(); }
});

test("a cancelled writer retains its paths until cleanup settles", async () => {
  const { runtime, runner } = fixture(2);
  runner.finishOnAbort = false;
  try {
    await runtime.start("original", [spec("original")]);
    runtime.cancel("original");
    const replace = () => runtime.start("next", [spec("next")], undefined, undefined, { proactive: true });
    await expect(replace()).rejects.toThrow(/conflict/i);
    expect(runner.order).toEqual(["original"]);
    runner.finish("original"); await runtime.wait(["original"]);
    await replace(); runner.finish("next");
  } finally { runner.finishOnAbort = true; runner.finish("original"); await runtime.close(); }
});
