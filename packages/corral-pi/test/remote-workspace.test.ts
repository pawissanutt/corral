import { expect, spyOn, test } from "bun:test";
import * as panelGit from "../src/ui/panels-git.ts";
import { RemoteRegistry } from "../src/host/remote/registry.ts";
import { contextPart, registerWorkspace, WorkspaceGit, type WorkspaceInputs } from "../src/host/remote/workspace.ts";
import { TodoLedger } from "../src/ui/todo.ts";

const context: WorkspaceInputs = { cwd: "/work", context_files: ["/work/AGENTS.md"], skills: [], prompts: [], tools: ["read"] };

test("the plan part reports a stale ledger instead of an empty plan", async () => {
  let fail = false;
  const ledger = new TodoLedger({ role: "assistant", project: "", store: "test" }, async () => {
    if (fail) throw new Error("read failed");
    return { container: { state: { todo: { plan: "P2", revision: 2, spec_revision: "test", phases: [{ id: "phase", label: "Do work",
      steps: [{ id: "s1", label: "Read source", status: { state: "in_progress" }, criteria: [] }] }] } } } };
  });
  const registry = new RemoteRegistry(), git = new WorkspaceGit(context.cwd, () => {});
  registerWorkspace(registry, { context: () => context, git, ledger: () => ledger,
    history: () => [{ at: "2026-01-01T00:00:00Z", revision: 1, summary: "P1" }] });
  try {
    await ledger.restore();
    const plan = registry.get("plan")!;
    const current = await plan({});
    expect(current).toMatchObject({ stale: false, plan: { revision: 2, steps: [{ id: "s1", state: "in_progress" }] } });
    fail = true;
    await expect(ledger.restore()).rejects.toThrow();
    expect(await plan({})).toEqual({ ...current, stale: true });
  } finally { git.close(); }
});

test("a context read waits for its own Git refresh, not later tool batches", async () => {
  const started = Array.from({ length: 3 }, () => Promise.withResolvers<void>());
  const branches = Array.from({ length: 3 }, () => Promise.withResolvers<string>());
  const root = spyOn(panelGit, "repositoryRoot").mockImplementation(async () => "/workspace");
  let calls = 0;
  const branch = spyOn(panelGit, "panelGit").mockImplementation(() => {
    const index = calls++;
    started[index]!.resolve();
    return branches[index]!.promise;
  });
  const seen: string[] = [];
  const workspace = new WorkspaceGit("/workspace", () => { seen.push(workspace.branch!); });
  try {
    const first = workspace.refresh();
    await started[0]!.promise;
    workspace.afterTool(); workspace.afterTool();
    const second = workspace.refresh();
    expect(workspace.refresh()).toBe(second);
    branches[0]!.resolve("main");
    await started[1]!.promise;
    workspace.afterTool();
    const third = workspace.refresh();
    expect(second).not.toBe(third);
    branches[1]!.resolve("feature");
    await Promise.all([first, second, started[2]!.promise]);
    expect(seen).toEqual(["main", "feature"]);
    workspace.close();
    branches[2]!.resolve("late");
    await third;
    expect(workspace.branch).toBe("feature");
    expect(calls).toBe(3);
  } finally {
    workspace.close();
    for (const b of branches) b.resolve("");
    branch.mockRestore(); root.mockRestore();
  }
});

test("workspace context exposes MCP state without transport or error details", () => {
  const part = contextPart({ ...context, mcp: { servers: [{ name: "docs", connected: true, url: "http://private" },
    { name: "issues", connected: false, error: "secret config" }] } });
  expect(part.context_files).toEqual(context.context_files);
  expect(part.mcp).toEqual([{ name: "docs", state: "connected" }, { name: "issues", state: "unavailable" }]);
});
