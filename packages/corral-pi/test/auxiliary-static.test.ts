// Additive actual-host prompt/schema profiles, not an inference comparison.
import { expect, test } from "bun:test";
import { cpSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import * as sdk from "@earendil-works/pi-coding-agent";
import { EventLog } from "../src/bridge/events.ts";
import { saveSession, sessionDir } from "../src/build/session-store.ts";
import { readBuildSettings } from "../src/build/settings.ts";
import { workspaceSettings } from "../src/host/config.ts";
import { loadModules } from "../src/host/modules.ts";
import { profileSettings } from "../src/host/resolved-profile.ts";
import { guardedFetch } from "../src/host/restrict.ts";
import { HostSession, authContext } from "../src/host/session.ts";
import { CorralClient } from "../src/tools/corral.ts";
import { resolvedProfile } from "./support/fake-engine.ts";
import { buildFixtureInstall, PACKAGE_ROOT } from "./support/fixture-install.ts";
import type { Role } from "../src/roles/types.ts";

test("auxiliary static deltas record actual host prompts and tool schemas for all roles", async () => {
  const assets = buildFixtureInstall();
  const cwd = mkdtempSync(join(tmpdir(), "corral-aux-static-"));
  const originalFetch = globalThis.fetch;
  try {
    for (const tree of ["src/roles", "assets"]) cpSync(join(PACKAGE_ROOT, tree), join(assets.dir, tree), { recursive: true });
    for (const role of ["worker", "reviewer", "assistant", "build"] satisfies Role[]) {
      const modules = await loadModules(assets.dir, role);
      const transport = modules.auth.transport?.(authContext());
      if (!transport) throw new Error("fixture transport missing");
      const network = guardedFetch(transport);
      globalThis.fetch = network.fetch;
      const identity = { store: "st-demo", project: "demo", role, task: "T-571", run: "R1" };
      async function profile(enabled: string[], expertSettings = true) {
        const model = "gpt-6.1-sol";
        const snapshot = resolvedProfile({ model: `openai-codex/${model}`, config: enabled.some(name => name === "fleet" || name === "subagents") ? {
          name: "coding", mcp: { servers: {} }, explore: { max_turns: 12, timeout_secs: 120 },
          delegation: { children: [{ name: "scout", model: `openai-codex/${model}`, effort: null,
            description: "Trace code paths", service_tier: null }], default_child: null, review_child: null, mode: "standard", routes: [] },
        } : null });
        const settings = workspaceSettings(cwd, role, undefined, profileSettings(snapshot));
        const build = role === "build" ? {
          dir: sessionDir(cwd, "B-test"), corral: "/unused", settings: readBuildSettings({}, snapshot),
          session: { version: 1 as const, id: "B-test", name: "fixture", created: "2026-01-01", updated: "2026-01-01",
            repoRoot: cwd, worktree: cwd, here: true, branch: null, base: null, bare: true as const, repository: false },
        } : undefined;
        if (build) saveSession(cwd, build.session);
        const host = await HostSession.create({ sdk, identity, cwd, agentDir: join(cwd, "agent"), model, modules, profile: snapshot, build,
          network, events: new EventLog(), capabilities: { catalog: 6, digest: "a".repeat(64), preset: "full", enabled },
          guidance: { projectText: false, settings: {
            ...settings.guidance.settings,
            ...(expertSettings ? { expert: { model, max_turns: 24, timeout_secs: 600, max_parallel: 1 } } : {}) } },
          client: new CorralClient({ corral: "/unused", root: cwd, cwd, identity }),
          sessionManager: sdk.SessionManager.inMemory(cwd),
        });
        try {
          await host.session.bindExtensions({});
          const prompt = host.session.systemPrompt.split(cwd).join("<fixture>").split(assets.dir).join("<assets>");
          const tools = host.session.agent.state.tools.map(({ name, description, parameters }) => ({ name, description, parameters }));
          return { prompt, tools, promptBytes: Buffer.byteLength(prompt), toolBytes: Buffer.byteLength(JSON.stringify(tools)) };
        } finally { await host.close(); }
      }
      const base = await profile([]);
      expect(base.tools.some(tool => tool.name === "task")).toBe(role === "build");
      expect(base.tools.filter(tool => ["agent_message", "agent_roster"].includes(tool.name))).toHaveLength(2);
      const fleet = await profile(role === "reviewer" ? ["fleet"] : ["fleet", "subagents"]);
      const task = fleet.tools.find(tool => tool.name === "task");
      if (role === "reviewer") {
        expect(task).toBeUndefined();
        expect(fleet.tools).toEqual(base.tools);
      } else {
        expect(task).toBeDefined();
        const schema = JSON.stringify(task!.parameters);
        expect(schema).toContain('"explore"');
        expect(schema.includes('"slice"')).toBe(role === "worker" || role === "build");
        expect(schema).toContain('"review"');
        expect(fleet.tools.filter(tool => ["agent_wait", "agent_cancel"].includes(tool.name))).toHaveLength(2);
        expect(fleet.prompt).toContain("Trace code paths");
      }
      if (role === "assistant") {
        const beforeExpert = await profile([], false);
        expect(base).toEqual(beforeExpert);
        expect(base.tools.some(tool => tool.name === "corral_expert")).toBe(false);
        const expert = await profile(["expert"]);
        expect(expert.tools.filter(tool => tool.name === "corral_expert")).toHaveLength(1);
        expect(expert.tools.filter(tool => tool.name !== "corral_expert")).toEqual(base.tools);
      }
      for (const preset of ["strict", "standard", "full"]) {
        const explore = preset !== "strict" && role !== "reviewer";
        const enabled = explore ? ["subagents"] : [];
        const candidate = enabled.length ? await profile(enabled) : base;
        const promptDelta = candidate.promptBytes - base.promptBytes;
        const toolDelta = candidate.toolBytes - base.toolBytes;
        console.log(`AUXILIARY_STATIC ${JSON.stringify({ role, preset, estimator: "utf8-json-bytes/4-v1", inference: false,
          scope: "additive auxiliary delta over same role with auxiliary disabled; not completed standard comparison", enabled,
          prompt_bytes_delta: promptDelta, tool_bytes_delta: toolDelta,
          prompt_tokens_delta_estimate: Math.ceil(candidate.promptBytes / 4) - Math.ceil(base.promptBytes / 4),
          tool_tokens_delta_estimate: Math.ceil(candidate.toolBytes / 4) - Math.ceil(base.toolBytes / 4),
          baseline: base, candidate })}`);
        if (!enabled.length) { expect(promptDelta).toBe(0); expect(toolDelta).toBe(0); }
        else if (role === "build") {
          // Build's built-in task schema is unchanged by adding a named child to the prompt.
          expect(promptDelta).toBeGreaterThan(0); expect(candidate.tools).toEqual(base.tools);
        } else { expect(promptDelta).toBeGreaterThanOrEqual(0); expect(toolDelta).toBeGreaterThan(0); }
      }
    }
  } finally { globalThis.fetch = originalFetch; assets.cleanup(); rmSync(cwd, { recursive: true, force: true }); }
}, 30_000);
