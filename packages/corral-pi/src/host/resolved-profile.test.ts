import { expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { parseBuildFlags } from "../build/launch.ts";
import { resolvedProfile } from "../../test/support/fake-engine.ts";
import { parseRunFlags, workspaceSettings } from "./config.ts";
import { profileSettings } from "./resolved-profile.ts";

test("a profile with no config enables no optional web, MCP or bash rules", () => {
  const raw = profileSettings(resolvedProfile());
  expect(raw).toEqual({});
  const { enabled } = workspaceSettings("/unused", "worker", "R1", raw, true).capabilities;
  for (const ability of ["web.enabled", "mcp.enabled", "bash_rules"]) expect(enabled).not.toContain(ability);
});

test("explicit --model wins over the model in a resolved profile file", () => {
  const dir = mkdtempSync(join(tmpdir(), "corral-profile-model-"));
  try {
    const profile = resolvedProfile({ model: "anthropic/profile-model", effort: "high" });
    const path = join(dir, "profile.json");
    writeFileSync(path, JSON.stringify(profile), { mode: 0o600 });
    const flags = ["--profile-file", path, "--model", "openai/override"];
    for (const config of [parseRunFlags("run", ["--dir", dir, ...flags], "/assets", {}, dir),
      parseRunFlags("chat", ["--dir", dir, ...flags], "/assets", {}, dir),
      parseBuildFlags(flags, "/assets", {}, dir).launch, parseBuildFlags(flags, "/assets", {}, dir, "code").launch]) {
      expect(config).toMatchObject({ provider: "openai", model: "openai/override", effort: "high", profile });
    }
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
