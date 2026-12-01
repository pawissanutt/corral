import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { bindBuildResume, parseBuildFlags } from "../build/launch.ts";
import { createSession } from "../build/session-store.ts";
import { buildHostConfig } from "./build.ts";
import { parseRunFlags, workspaceSettings } from "./config.ts";
import { resolvedProfile, writeFakeEngine } from "../../test/support/fake-engine.ts";
import { parseFallbackSettings } from "./fallback-settings.ts";


test("flags name the engine run or task reviewer without a legacy launch message", () => {
  const flags = ["--dir", "runs/T-1/R1", "--socket", "socket", "--prompt-file", "prompt.md",
    "--corral", "/test/corral-next", "--model", "anthropic/claude-opus-4-8", "--effort", "high"];
  const env = { CORRAL_NEXT_ROOT: "/fixture", CORRAL_TASK: "T-1", CORRAL_RUN: "R1" };
  const run = parseRunFlags("run", flags, "/assets", { ...env, CORRAL_ACTOR: "agent" }, "/fixture/work");
  expect(run.identity).toMatchObject({ role: "worker", task: "T-1", run: "R1" });
  expect(run.local).toMatchObject({ id: "T-1/R1", dir: "/fixture/work/runs/T-1/R1", socket: "/fixture/work/socket" });
  expect(run).toMatchObject({ root: "/fixture", corral: "/test/corral-next", provider: "anthropic", effort: "high",
    promptFile: "/fixture/work/prompt.md" });
  expect(parseRunFlags("run", flags, "/assets", { ...env, CORRAL_ACTOR: "reviewer" }, "/fixture/work").local?.id)
    .toBe("T-1/reviewer");
});

test("terminal chat discovers the nearest workspace and keeps the launch directory", () => {
  const outer = mkdtempSync(join(tmpdir(), "corral-terminal-chat-"));
  try {
    const root = join(outer, "workspace"), cwd = join(root, "project", "nested");
    for (const workspace of [outer, root]) {
      mkdirSync(join(workspace, ".corral-next"), { recursive: true });
      writeFileSync(join(workspace, ".corral-next", "corral.toml"), "");
    }
    mkdirSync(cwd, { recursive: true });
    const dir = join(root, ".corral-next", "terminal-chat");
    const corral = writeFakeEngine(outer, { "profiles resolve": { stdout: "null\n" } }).path;
    const flags = ["--corral", corral];
    expect(parseRunFlags("chat", flags, "/assets", {}, cwd)).toMatchObject({
      root, cwd, corral, local: { id: "terminal-chat", dir },
      sessionDir: join(dir, "sessions"), freshSession: false,
    });
    expect(parseRunFlags("chat", [...flags, "--new"], "/assets", {}, cwd)).toMatchObject({ local: { dir }, freshSession: true });
    expect(parseRunFlags("chat", flags, "/assets", { CORRAL_NEXT_ROOT: outer }, cwd).root).toBe(outer);
  } finally { rmSync(outer, { recursive: true, force: true }); }
});

test("only implicit terminal chat requires a workspace", () => {
  const cwd = mkdtempSync(join(tmpdir(), "corral-chat-no-workspace-"));
  try {
    expect(() => parseRunFlags("chat", [], "/assets", {}, cwd)).toThrow();
    const dir = join(cwd, "chat", "thread");
    expect(parseRunFlags("chat", ["--dir", "chat/thread", "--corral", "bin/corral-next", "--socket", "socket"],
      "/assets", {}, cwd)).toMatchObject({
      root: cwd, cwd, corral: join(cwd, "bin", "corral-next"), freshSession: false,
      local: { id: "thread", dir, socket: join(cwd, "socket") }, sessionDir: join(dir, "sessions"),
    });
  } finally { rmSync(cwd, { recursive: true, force: true }); }
});

test("fallback uses explicit ordered provider models and cannot point at the launch model", () => {
  const parse = (flags: readonly string[]) => parseRunFlags("chat", ["--dir", "test", "--model", "anthropic-api/claude-opus-5-5", ...flags],
    "/assets", { CORRAL_NEXT_ROOT: "/fixture" }, "/fixture");
  expect(parse(["--fallback", "anthropic/claude-opus-5-5", "--fallback", "openai/gpt-5.4"])).toMatchObject({
    provider: "anthropic-api", fallback: [{ provider: "anthropic", model: "claude-opus-5-5" }, { provider: "openai", model: "gpt-5.4" }],
  });
  for (const invalid of ["unknown/model", "gpt-5.4", "openai/", "anthropic-api/claude-opus-5-5"]) {
    expect(() => parse(["--fallback", invalid])).toThrow();
  }
  expect(() => parse(["--connection", "anthropic-api"])).toThrow("--model anthropic-api/<model>");
  expect(() => parse(["--paid-route", "openai/gpt-5.4"])).toThrow("--fallback");
  expect(() => parse(["--max-usd", "3"])).toThrow();
});

test("terminal starts resolve the terminal default or explicit workspace profile", () => {
  const root = mkdtempSync(join(tmpdir(), "corral-startup-profile-"));
  try {
    const profile = resolvedProfile({ model: "anthropic/claude-opus-4-8" });
    const engine = writeFakeEngine(root, { "profiles resolve": { result: profile }, "config get": { stdout: "null\n" } });
    const prefix = ["--corral", engine.path];
    const env = { CORRAL_NEXT_ROOT: root };
    const chat = (...flags: string[]) => parseRunFlags("chat", [...prefix, ...flags], "/assets", env, root);
    const build = (...flags: string[]) => parseBuildFlags([...prefix, ...flags], "/assets", env, root).launch;
    expect(chat()).toMatchObject({ model: profile.model, profile });
    expect(build()).toMatchObject({ model: profile.model, profile });
    expect(build("--profile", "demo")).toMatchObject({ model: profile.model, profile });
    expect(engine.calls().filter(argv => argv.includes("resolve")).map(argv => argv.slice(4))).toEqual([
      ["--startup", "terminal", "--json"], ["--startup", "terminal", "--json"], ["demo", "--json"],
    ]);
    expect(chat("--provider", "openai")).toMatchObject({ provider: "openai", model: undefined });
    expect(build("--resume", "B-existing").profile).toBeUndefined();
    expect(() => build("--resume=")).toThrow("Invalid build session id");
    expect(parseRunFlags("chat", ["--dir", "managed"], "/assets", {}, root).model).toBe("gpt-6.1-sol");
    expect(parseRunFlags("run", ["--dir", "managed"], "/assets", {}, root).model).toBe("gpt-6.1-sol");
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("a managed Build takes its startup profile from the daemon file, not the terminal default", () => {
  const root = mkdtempSync(join(tmpdir(), "corral-build-startup-"));
  try {
    const engine = writeFakeEngine(root, { "config get": { stdout: "null\n" } });
    const path = join(root, "profile.json");
    const profile = resolvedProfile({ model: "anthropic/dedicated" });
    writeFileSync(path, JSON.stringify(profile));
    const managed = (...flags: string[]) => parseBuildFlags(["--headless", "--id", "B-managed", "--corral", engine.path, ...flags],
      "/assets", { CORRAL_NEXT_ROOT: root, CORRAL_PI_MANAGED_BUILD: "1" }, root).launch;
    expect(managed()).toMatchObject({ provider: "openai-codex", model: "gpt-6.1-sol" });
    expect(managed("--profile-file", path, "--effort", "high", "--fallback", "openai/backup")).toMatchObject({
      provider: "anthropic", model: "anthropic/dedicated", effort: "high", profile,
      fallback: [{ provider: "openai", model: "backup" }],
    });
    expect(engine.calls().some(argv => argv.includes("profiles"))).toBeFalse();
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("Build launch and child profiles use provider-qualified models and preserve fallback order", () => {
  const dir = mkdtempSync(join(tmpdir(), "corral-profile-fallback-"));
  try {
    const file = join(dir, "profile.json");
    const model = "anthropic-api/claude-opus-5-5";
    const profile = resolvedProfile({ model, fallback: ["openai-codex/gpt-6.2-sol", "anthropic/claude-opus-5-5"], config: {
      name: "coding", mcp: { servers: {} }, delegation: {
        mode: "standard", routes: [], default_child: "metered", review_child: null,
        children: [{ name: "metered", model, effort: null, service_tier: null, description: null }],
      },
    } });
    const parse = () => parseBuildFlags(["--here", "--data-dir", dir, "--profile-file", file], "/assets", {}, dir).launch;
    writeFileSync(file, JSON.stringify(profile));
    const launch = parse();
    expect(launch).toMatchObject({ provider: "anthropic-api", model,
      fallback: [{ provider: "openai-codex", model: "gpt-6.2-sol" }, { provider: "anthropic", model: "claude-opus-5-5" }] });
    expect(launch.settings).toMatchObject({ defaultChild: "metered", profiles: [{ name: "metered", model }] });
    writeFileSync(file, JSON.stringify({ ...profile, args: ["--connection", "anthropic-api"] }));
    expect(parse).toThrow("--model anthropic-api/<model>");
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test("hosted routes are explicit per tool and never inherited from a bare checkout", () => {
  const raw = { hosted_tools: { web_search: "anthropic/claude-4", image_gen: "openai/gpt-image-1" } };
  for (const role of ["build", "worker", "assistant", "reviewer"] as const) {
    expect(workspaceSettings("/unused", role, undefined, raw, true).capabilities.hosted_tools).toEqual({
      web_search: { provider: "anthropic", model: "claude-4" }, image_gen: { provider: "openai", model: "gpt-image-1" },
    });
    expect(workspaceSettings("/unused", role, undefined, raw).capabilities.hosted_tools).toBeUndefined();
  }
  const image = (value: string) => workspaceSettings("/unused", "worker", undefined, { hosted_tools: { image_gen: value } }, true);
  expect(image("off").capabilities.hosted_tools).toEqual({ image_gen: "off" });
  for (const invalid of ["anthropic/claude", "openai/sk-example", "openai/https://example", "openai/image\n", "openai/"]) {
    expect(() => image(invalid)).toThrow("invalid hosted_tools.image_gen selector");
  }
});

test("workspace [fallback] settings validate providers and children opt-in", () => {
  expect(parseFallbackSettings(undefined)).toEqual({ children: false, providers: {} });
  expect(parseFallbackSettings({
    children: true,
    providers: { "openai-codex": ["openai"], anthropic: ["anthropic-api"] },
  })).toEqual({
    children: true,
    providers: { "openai-codex": ["openai"], anthropic: ["anthropic-api"] },
  });
  for (const invalid of [
    { unknown: true },
    { providers: { openai: ["anthropic-api"] } },
    { providers: { "openai-codex": ["llama.cpp"] } },
    { providers: { "openai-codex": ["openai-codex"] } },
    { providers: { "openai-codex": ["openai", "openai"] } },
    { providers: { "openai-codex": ["not-a-provider"] } },
  ]) {
    expect(() => parseFallbackSettings(invalid)).toThrow(".corral-next/pi.toml");
  }
  expect(workspaceSettings("/unused", "build", undefined, { fallback: { children: true, providers: { "openai-codex": ["openai"] } } }).fallbackPolicy)
    .toEqual({ children: true, providers: { "openai-codex": ["openai"] } });
});

test("--no-fallback and profile fallback = [] opt out and allow CLI overrides", () => {
  const dir = mkdtempSync(join(tmpdir(), "corral-no-fallback-"));
  try {
    const model = "openai-codex/gpt-6.2-sol";
    for (const [name, fallback] of [["opted-out", []], ["with-list", ["openai/gpt-6.2-sol"]]] as const) {
      writeFileSync(join(dir, `${name}.json`), JSON.stringify(resolvedProfile({ model, fallback: [...fallback] })));
    }
    expect(parseRunFlags("chat", ["--dir", "test", "--no-fallback"], "/assets", { CORRAL_NEXT_ROOT: dir }, dir).noFallback).toBe(true);
    expect(() => parseRunFlags("chat", ["--dir", "test", "--no-fallback", "--fallback", "openai/gpt-6.2-sol"],
      "/assets", { CORRAL_NEXT_ROOT: dir }, dir)).toThrow("--no-fallback cannot be combined with --fallback");

    const build = (...flags: string[]) => parseBuildFlags(["--here", "--data-dir", dir, ...flags], "/assets", {}, dir).launch;
    const optedOut = build("--profile-file", "opted-out.json");
    expect(optedOut).toMatchObject({ noFallback: true });
    expect(optedOut.fallback).toBeUndefined();
    const overridden = build("--profile-file", "opted-out.json", "--fallback", "openai/gpt-6.2-sol");
    expect(overridden).toMatchObject({ fallback: [{ provider: "openai", model: "gpt-6.2-sol" }] });
    expect(overridden.noFallback).toBeUndefined();
    const cliOptedOut = build("--profile-file", "with-list.json", "--no-fallback");
    expect(cliOptedOut).toMatchObject({ noFallback: true });
    expect(cliOptedOut.fallback).toBeUndefined();
    expect(() => build("--no-fallback", "--fallback", "openai/gpt-6.2-sol")).toThrow("--no-fallback cannot be combined with --fallback");
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test("build --resume honors --no-fallback over workspace policy and saved route fallback", () => {
  const dir = mkdtempSync(join(tmpdir(), "corral-resume-no-fallback-"));
  try {
    const baseLaunch = parseBuildFlags(["--here", "--data-dir", dir, "--model", "openai-codex/gpt-6.2-sol"], "/assets", {}, dir).launch;
    const saved = createSession({ ...baseLaunch, provider: "openai-codex", model: "openai-codex/gpt-6.2-sol",
      fallback: [{ provider: "openai", model: "gpt-6.2-sol" }] }, { worktree: dir, branch: null, base: null });
    const plain = createSession({ ...baseLaunch, provider: "openai-codex", model: "openai-codex/gpt-6.2-sol" },
      { worktree: dir, branch: null, base: null });
    const optedOut = createSession({ ...baseLaunch, provider: "openai-codex", model: "openai-codex/gpt-6.2-sol", noFallback: true },
      { worktree: dir, branch: null, base: null });

    for (const record of [saved, plain]) {
      const parsed = parseBuildFlags(["--resume", record.id, "--no-fallback"], "/assets", { CORRAL_NEXT_ROOT: dir }, dir);
      const bound = bindBuildResume(parsed.launch, record);
      expect(bound.noFallback).toBe(true);
      expect(bound.fallback).toBeUndefined();
      const boundConfig = buildHostConfig(bound, record, "/assets", parsed.local);
      expect(boundConfig.noFallback).toBe(true);
      expect(boundConfig.fallback).toBeUndefined();
      const directConfig = buildHostConfig(parsed.launch, record, "/assets", parsed.local);
      expect(directConfig.noFallback).toBe(true);
      expect(directConfig.fallback).toBeUndefined();
    }

    const plainResume = parseBuildFlags(["--resume", plain.id], "/assets", { CORRAL_NEXT_ROOT: dir }, dir);
    expect(bindBuildResume(plainResume.launch, plain).noFallback).toBeUndefined();

    const optedOutResume = parseBuildFlags(["--resume", optedOut.id], "/assets", { CORRAL_NEXT_ROOT: dir }, dir);
    const boundOptedOut = bindBuildResume(optedOutResume.launch, optedOut);
    expect(boundOptedOut.noFallback).toBe(true);
    expect(buildHostConfig(boundOptedOut, optedOut, "/assets", optedOutResume.local).noFallback).toBe(true);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
