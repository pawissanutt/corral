// Flag-based launches consume the engine's resolved profile.
import { existsSync } from "node:fs";
import { createHash } from "node:crypto";
import { basename, dirname, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { z } from "zod";

import type { AwsBinding } from "../auth/aws.ts";
import type { CapabilityGuidance } from "../capabilities/guidance.ts";
import { type ProviderId, isAwsRegion, isProviderId } from "../auth/providers.ts";
import { DEFAULT_MAX_PARALLEL } from "../build/types.ts";
import type { CapabilitySet, HostIdentity } from "../roles/types.ts";
import { WebSettingsSchema } from "../extensions/web/settings.ts";
import { McpSettingsSchema } from "./mcp-settings.ts";
import { JobSettingsSchema } from "../extensions/jobs/settings.ts";
import { LlamaCppSettingsSchema, type LlamaCppSettings } from "../auth/local.ts";
import { parseHostedTools, type HostedSettings } from "./hosted-settings.ts";
import { parseFallbackSettings, type FallbackSettings } from "./fallback-settings.ts";
import type { SummaryProfile } from "./summary.ts";
import { launchProfileFile, PROFILE_WORKSPACE_REQUIRED, profileFlags, profileSettings, requirePiProfile, resolveProfile,
  type ResolvedProfile } from "./resolved-profile.ts";

export type UiMode = "rich" | "plain";

export interface HostCapabilities extends CapabilitySet {
  readonly hosted_tools?: HostedSettings;
  readonly llama_cpp?: LlamaCppSettings;
}

export interface ModelChoice {
  readonly provider: ProviderId;
  readonly model: string;
}

export interface HostConfig {
  readonly identity: HostIdentity;
  readonly pane: string | null;
  /** Flag launches have a run directory and public local socket, not an inherited binding. */
  readonly local: { dir: string; id: string; socket: string; headless: boolean };
  readonly cwd: string;
  readonly root: string;
  readonly corral: string;
  readonly assets: string;
  readonly runtimeDir: string;
  readonly sessionDir: string;
  readonly freshSession?: boolean;
  /** The workspace's own terminal conversation, not a daemon-managed chat. */
  readonly terminalChat?: true;
  readonly todo?: boolean;
  readonly capabilities?: HostCapabilities;
  /** The snapshot's settings and project-text trust; absent from a corral that predates them. */
  readonly guidance?: CapabilityGuidance;
  readonly model?: string;
  readonly provider?: ProviderId;
  readonly profile?: ResolvedProfile;
  readonly startupFlags?: ModelFlags;
  readonly skills?: unknown;
  readonly fallback?: readonly ModelChoice[];
  readonly noFallback?: boolean;
  readonly fallbackPolicy?: FallbackSettings;
  /** The non-secret Amazon Bedrock binding corral read at dispatch; absent means none. */
  readonly aws?: AwsBinding;
  readonly effort?: string;
  readonly promptFile?: string;
  readonly quickSummary?: boolean;
  readonly summary?: SummaryProfile;
  readonly ui?: UiMode;
  /** `--plan`: start in plan mode unless the conversation is already planning. */
  readonly planMode?: boolean;
}

type Json = Record<string, unknown>;

export const modelFlags = {
  model: { type: "string" }, provider: { type: "string" }, effort: { type: "string" },
  fallback: { type: "string", multiple: true },
  "no-fallback": { type: "boolean" },
  "aws-profile": { type: "string" }, "aws-region": { type: "string" },
} as const;

export class RemovedModelOption extends Error {}

export function rejectRemovedModelOptions(argv: readonly string[]): void {
  for (const [index, value] of argv.entries()) {
    const [flag, inline] = value.split("=", 2);
    if (flag === "--connection") {
      const provider = (inline ?? argv[index + 1]) === "openai-api" ? "openai" : "anthropic-api";
      throw new RemovedModelOption(`--connection was removed; use --model ${provider}/<model> or --provider ${provider}`);
    }
    if (flag === "--paid-route") throw new RemovedModelOption("--paid-route was removed; use --fallback <provider>/<model>");
  }
}

export type ModelFlags = { model?: string; provider?: string; effort?: string; fallback?: readonly string[];
  "no-fallback"?: boolean; "aws-profile"?: string; "aws-region"?: string };

export function qualifiedModel(selector: string): ModelChoice | undefined {
  const match = /^([^/]+)\/([^\s\p{Cc}]+)$/u.exec(selector);
  return match && isProviderId(match[1]) ? { provider: match[1], model: match[2]! } : undefined;
}

export function mergeProfileFlags(profile: ResolvedProfile | null | undefined, overrides: ModelFlags, forwardedArgs = false): ModelFlags {
  const { args, ...defaults } = profileFlags(profile);
  rejectRemovedModelOptions(args);
  // Non-model arguments on a managed run/chat have already been forwarded by the engine.
  const configured = parseArgs({ args, options: modelFlags, strict: !forwardedArgs }).values as ModelFlags;
  const flags = { ...defaults, ...configured,
    ...(configured["no-fallback"] && !configured.fallback?.length ? { fallback: undefined } : {}),
    ...(configured.fallback?.length && !configured["no-fallback"] ? { "no-fallback": undefined } : {}),
    ...(overrides.model !== undefined ? { provider: undefined } : {}),
    ...(overrides.provider !== undefined && overrides.model === undefined ? { model: undefined } : {}),
    ...overrides,
  };
  if (overrides["no-fallback"] && !overrides.fallback?.length) flags.fallback = undefined;
  if (overrides.fallback?.length && !overrides["no-fallback"]) flags["no-fallback"] = undefined;
  return flags;
}

export function checkLaunchFallback(selector: string, fallbacks: readonly ModelChoice[] = []): void {
  if (fallbacks.some(choice => `${choice.provider}/${choice.model}` === selector)) {
    throw new Error(`--fallback ${selector} matches the launch model`);
  }
}

export function modelSettings(values: ModelFlags): { provider: ProviderId; model: string; effort?: string; aws?: AwsBinding; fallback?: ModelChoice[]; noFallback?: boolean };
export function modelSettings(values: ModelFlags, mode: "startup"): { provider?: ProviderId; model?: string; effort?: string; aws?: AwsBinding; fallback?: ModelChoice[]; noFallback?: boolean };
export function modelSettings(values: ModelFlags, mode?: "startup") {
  if (values["no-fallback"] && values.fallback?.length) {
    throw new Error("--no-fallback cannot be combined with --fallback");
  }
  const prefix = values.model?.split("/", 1)[0];
  const qualified = values.model?.includes("/") && isProviderId(prefix) ? prefix : undefined;
  const provider = values.provider ?? qualified ?? (mode === "startup" && values.model === undefined ? undefined : "openai-codex");
  if ((provider !== undefined && !isProviderId(provider)) || (qualified && qualified !== provider)) {
    throw new Error("invalid --provider or conflicting --model provider");
  }
  // Only engine-managed run/chat retain their historical implicit launch route.
  const model = values.model ?? (mode !== "startup" ? (provider === "openai-codex" ? "gpt-6.1-sol"
    : provider === "anthropic" ? "claude-opus-4-8" : undefined) : undefined);
  if ((model !== undefined && (!model || /\s|\0/.test(model) || model === `${provider}/`)) ||
      (mode !== "startup" && model === undefined)) throw new Error(`pass --model <${provider}/id>`);
  const region = values["aws-region"];
  const profile = values["aws-profile"];
  let aws: AwsBinding | undefined;
  if (profile !== undefined || region !== undefined) {
    if (!profile || !/^[A-Za-z0-9_.+=,@-]{1,64}$/.test(profile) || !region || !isAwsRegion(region)) {
      throw new Error("--aws-profile and --aws-region require a valid AWS profile and region");
    }
    aws = { profile, region };
  }
  const fallback = values.fallback?.map(value => {
    const choice = qualifiedModel(value);
    if (!choice) throw new Error("--fallback requires a known <provider>/<model>");
    return choice;
  });
  if (model !== undefined) checkLaunchFallback(qualified ? model : `${provider}/${model}`, fallback);
  return { provider, model, ...(values.effort ? { effort: values.effort } : {}),
    ...(aws ? { aws } : {}), ...(fallback?.length ? { fallback } : {}), ...(values["no-fallback"] ? { noFallback: true } : {}) };
}

const COMMON_ABILITIES = ["ask_user", "todo", "queue_control", "context_files", "skills", "compaction", "tool_search"];
const WORK_ABILITIES = ["codemode", "subagents", "background_shell"];
const ABILITIES: Readonly<Record<"worker" | "reviewer" | "assistant" | "build", readonly string[]>> = {
  worker: [...COMMON_ABILITIES, ...WORK_ABILITIES, "fleet", "lsp", "session_export"],
  reviewer: [...COMMON_ABILITIES, "session_export"],
  assistant: [...COMMON_ABILITIES, ...WORK_ABILITIES, "fleet", "lsp"],
  build: [...COMMON_ABILITIES, ...WORK_ABILITIES, "lsp"],
};

const ExploreConfigSchema = z.strictObject({
  model: z.string().max(256).refine(selector => qualifiedModel(selector) !== undefined, "expected a known <provider>/<model>").optional(),
  max_turns: z.number().int().min(1).max(64).optional(),
  timeout_secs: z.number().int().min(1).max(600).optional(),
}).optional();
/** Research ceilings, not targets: most runs stop well before them. */
export const EXPLORE_DEFAULT_MAX_TURNS = 24;
export const EXPLORE_DEFAULT_TIMEOUT_SECS = 300;

export function workspaceSettings(_root: string, role: keyof typeof ABILITIES, run: string | undefined, raw: Json, workspaceBound = false) {
  const hosted = workspaceBound ? parseHostedTools(raw.hosted_tools) : undefined;
  const enabled = [...ABILITIES[role]];
  if (role === "assistant" || role === "build" || (role === "worker" && run)) enabled.push("checkpoints");
  if (raw.bash_rules !== undefined) enabled.push("bash_rules");
  if (raw.hooks !== undefined && role === "worker") enabled.push("hooks");
  if (raw.browser !== undefined && role !== "reviewer") enabled.push("browser");
  if (role === "assistant" && raw.expert !== undefined) enabled.push("expert");
  const web = raw.web === undefined ? undefined : WebSettingsSchema.parse(raw.web);
  if (web) enabled.push("web.enabled");
  const configuredMcp = raw.mcp === undefined ? undefined : McpSettingsSchema.parse(raw.mcp);
  const mcp = configuredMcp && Object.keys(configuredMcp.servers).length > 0 ? configuredMcp : undefined;
  if (mcp) enabled.push("mcp.enabled");
  const local = raw.llama_cpp === undefined ? undefined : LlamaCppSettingsSchema.parse(raw.llama_cpp);
  if (local) enabled.push("llama_cpp.enabled");
  const fallbackPolicy = parseFallbackSettings(raw.fallback);
  const standaloneExplore = role === "assistant" || role === "worker";
  const explore = ExploreConfigSchema.safeParse(standaloneExplore ? raw.explore : undefined);
  if (!explore.success) {
    throw new Error(`Profile config [explore]: ${explore.error.issues.map(issue => issue.message).join("; ")}`);
  }
  const guidance: CapabilityGuidance = {
    projectText: true,
    settings: {
      ...Object.fromEntries(["lsp", "browser", "hooks", "bash_rules"].flatMap(key =>
        raw[key] && typeof raw[key] === "object" ? [[key, raw[key] as Json]] : [])),
      ...(enabled.includes("subagents") ? {
        subagents: { model: explore.data?.model ?? null, max_parallel: DEFAULT_MAX_PARALLEL,
          max_turns: explore.data?.max_turns ?? EXPLORE_DEFAULT_MAX_TURNS, timeout_secs: explore.data?.timeout_secs ?? EXPLORE_DEFAULT_TIMEOUT_SECS },
      } : {}),
      ...(enabled.includes("expert") ? { expert: raw.expert as Json } : {}),
      ...(enabled.includes("background_shell") ? { background_shell: JobSettingsSchema.parse(raw.background_shell ?? {
        max_jobs: 4, max_output_bytes: 8 * 1024 * 1024, max_runtime_secs: 3600, wait_ms: 10_000,
      }) } : {}),
    },
  };
  const capabilities: HostCapabilities = {
    catalog: 10, enabled, ...(hosted ? { hosted_tools: hosted } : {}), ...(web ? { web } : {}), ...(mcp ? { mcp } : {}), ...(local ? { llama_cpp: local } : {}),
  };
  return { capabilities, guidance, todo: enabled.includes("todo"), fallbackPolicy, skills: raw.skills };
}

export function sessionSocket(dir: string, env: NodeJS.ProcessEnv): string {
  const runtime = env.XDG_RUNTIME_DIR;
  const parent = runtime ? join(runtime, "corral-next") : join("/tmp", `corral-next-${process.getuid?.() ?? -1}`);
  return join(parent, `${createHash("sha256").update(dir).digest("hex").slice(0, 16)}.sock`);
}

export function findWorkspaceRoot(env: NodeJS.ProcessEnv, cwd: string): string | undefined {
  if (env.CORRAL_NEXT_ROOT) return resolve(cwd, env.CORRAL_NEXT_ROOT);
  for (let cur = cwd; ; cur = dirname(cur)) {
    if (existsSync(join(cur, ".corral-next", "corral.toml"))) return cur;
    if (cur === dirname(cur)) return undefined;
  }
}

// Engine-managed launches always resolve a route during flag parsing.
export function parseRunFlags(command: "run", argv: readonly string[], assets: string,
  env?: NodeJS.ProcessEnv, cwd?: string): HostConfig & ModelChoice;
export function parseRunFlags(command: "run" | "chat", argv: readonly ["--dir", string, ...string[]], assets: string,
  env?: NodeJS.ProcessEnv, cwd?: string): HostConfig & ModelChoice;
export function parseRunFlags(command: "run" | "chat", argv: readonly string[], assets: string,
  env?: NodeJS.ProcessEnv, cwd?: string): HostConfig;
export function parseRunFlags(command: "run" | "chat", argv: readonly string[], assets: string,
  env: NodeJS.ProcessEnv = process.env, cwd = process.cwd()): HostConfig {
  rejectRemovedModelOptions(argv);
  const { values } = parseArgs({ args: [...argv], options: {
    ...modelFlags, dir: { type: "string" }, socket: { type: "string" }, "prompt-file": { type: "string" },
    corral: { type: "string" }, project: { type: "string" }, headless: { type: "boolean" }, "profile-file": { type: "string" },
    ...(command === "chat" ? { new: { type: "boolean" }, plan: { type: "boolean" }, profile: { type: "string" } } as const : {}),
  } });
  if (!values.dir && (command === "run" || values.dir !== undefined)) {
    throw new Error(`corral-pi ${command} requires --dir <session-directory>`);
  }
  if (values.dir && values.new) throw new Error("--new is only available for terminal chat without --dir");
  const name = typeof values.profile === "string" ? values.profile : undefined;
  if (name !== undefined && values["profile-file"] !== undefined) throw new Error("Send one of --profile and --profile-file");
  const workspace = !values.dir || name !== undefined ? findWorkspaceRoot(env, cwd) : env.CORRAL_NEXT_ROOT;
  if (name !== undefined && !workspace) throw new Error(PROFILE_WORKSPACE_REQUIRED);
  const root = workspace ? resolve(cwd, workspace) : values.dir ? cwd : undefined;
  if (!root) throw new Error("corral-pi chat is outside a Corral workspace");
  const corral = values.corral !== undefined ? resolve(cwd, values.corral) : !values.dir || name !== undefined ? "corral-next" : "";
  const profile = values["profile-file"] !== undefined ? launchProfileFile(resolve(cwd, values["profile-file"]))
    : name !== undefined ? requirePiProfile(resolveProfile(corral, root, { name }))
    : !values.dir ? requirePiProfile(resolveProfile(corral, root, { startup: "terminal" })) : null;
  const model = mergeProfileFlags(profile, values, Boolean(values.dir && values["profile-file"]));
  const dir = values.dir ? resolve(cwd, values.dir) : join(root, ".corral-next", "terminal-chat");
  const actor = env.CORRAL_ACTOR;
  if (command === "run" && actor !== undefined && actor !== "agent" && actor !== "reviewer") {
    throw new Error("CORRAL_ACTOR must be agent or reviewer for corral-pi run");
  }
  const role = command === "chat" ? "assistant" : actor === "reviewer" ? "reviewer" : "worker";
  const task = env.CORRAL_TASK || undefined;
  const run = env.CORRAL_RUN || undefined;
  const id = role === "assistant" ? basename(dir) : task ? `${task}/${role === "reviewer" ? "reviewer" : run ?? basename(dir)}` : basename(dir);
  return {
    identity: { store: "local", project: values.project ?? "", role, task, run,
      ...(role === "assistant" ? { assistant: id } : {}) },
    cwd, root, corral, assets, pane: null,
    local: { dir, id, socket: values.socket ? resolve(cwd, values.socket) : sessionSocket(dir, env),
      headless: values.headless === true || !process.stdin.isTTY },
    sessionDir: join(dir, "sessions"), runtimeDir: join(dir, "runtime"),
    ...(!values.dir ? { terminalChat: true, startupFlags: values } as const : {}),
    freshSession: values.new === true || env.CORRAL_FRESH === "1",
    ...(values.plan ? { planMode: true } : {}),
    ...(values["prompt-file"] ? { promptFile: resolve(cwd, values["prompt-file"]) } : {}),
    ...(profile ? { profile } : {}),
    ...workspaceSettings(root, role, run, profileSettings(profile), workspace !== undefined),
    ...(values.dir ? modelSettings(model) : modelSettings(model, "startup")),
  };
}
