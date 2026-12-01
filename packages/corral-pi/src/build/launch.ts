import { realpathSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { homedir } from "node:os";
import { isAbsolute, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { corralPiDirectory } from "../auth/paths.ts";
import { findWorkspaceRoot, mergeProfileFlags, modelFlags, modelSettings, rejectRemovedModelOptions, type ModelFlags } from "../host/config.ts";
import { corralConfigValue, launchProfileFile, PROFILE_WORKSPACE_REQUIRED, requirePiProfile, resolveProfile, ResolvedProfileSchema } from "../host/resolved-profile.ts";
import type { BuildLaunchOptions, BuildSessionRecord } from "./types.ts";
import { validateBuildId } from "./session-store.ts";
import { readBuildSettings } from "./settings.ts";

export interface LocalBuildOptions {
  readonly id?: string;
  readonly socket?: string;
  readonly headless: boolean;
  /** A new Code session operates from the invocation directory, even in a Git subdirectory. */
  readonly codeCwd?: string;
  /** `--plan`: start in plan mode. */
  readonly plan?: boolean;
  readonly startupFlags?: ModelFlags;
}

export function buildDataRoot(value: string | undefined, env = process.env, cwd = process.cwd()): string {
  // Do not create the directory whose absence keeps a legacy installation's logins in use.
  const data = env.XDG_DATA_HOME;
  return value ? resolve(cwd, value)
    : corralPiDirectory(join(data && isAbsolute(data) ? data : join(homedir(), ".local", "share"), "corral", "corral-pi"));
}

export function parsePruneFlags(argv: readonly string[], env = process.env, cwd = process.cwd()):
  { dataRoot: string; dryRun: boolean; session?: string; json?: true } | undefined {
  if (!argv.some(arg => /^--(?:prune|dry-run|session|json)(?:=|$)/.test(arg))) return undefined;
  const { values } = parseArgs({ args: [...argv], options: {
    prune: { type: "boolean" }, "dry-run": { type: "boolean" }, "data-dir": { type: "string" },
    session: { type: "string" }, json: { type: "boolean" },
  } });
  if (!values.prune) throw new Error("--dry-run, --session and --json require --prune");
  if (values.session !== undefined) validateBuildId(values.session);
  if (values.json && !values.session) throw new Error("--json requires --session");
  return { dataRoot: buildDataRoot(values["data-dir"], env, cwd), dryRun: values["dry-run"] === true,
    ...(values.session ? { session: values.session } : {}), ...(values.json ? { json: true as const } : {}) };
}

function resolvedRepo(path: string): string | undefined {
  try { return realpathSync(path); } catch { return undefined; }
}

export function parseBuildFlags(argv: readonly string[], assets: string, env = process.env,
  cwd = process.cwd(), command: "build" | "code" = "build", inheritedWorkspace?: string | null): { launch: BuildLaunchOptions; local: LocalBuildOptions } {
  rejectRemovedModelOptions(argv);
  const options = {
    ...modelFlags, "data-dir": { type: "string" }, socket: { type: "string" }, corral: { type: "string" },
    project: { type: "string" }, profile: { type: "string" }, "profile-file": { type: "string" }, name: { type: "string" }, resume: { type: "string" },
    id: { type: "string" },
    here: { type: "boolean" }, headless: { type: "boolean" }, plan: { type: "boolean" },
  } as const;
  const { values } = parseArgs({ args: [...argv], options });
  if (values.id !== undefined) {
    validateBuildId(values.id);
    if (values.resume !== undefined) throw new Error("--id and --resume are mutually exclusive");
  }
  // Resume binds to session.json, not to workspace discovery in the caller's directory.
  const resume = values.resume;
  const resuming = resume !== undefined;
  if (resuming) validateBuildId(resume);
  if (values.profile !== undefined && values["profile-file"] !== undefined) throw new Error("Send one of --profile and --profile-file");
  if (resuming && values.profile !== undefined) throw new Error("--resume uses the recorded profile, not --profile");
  const trustedCode = command === "code";
  const git = resuming ? undefined : spawnSync("git", ["rev-parse", "--show-toplevel"], { cwd, encoding: "utf8" });
  if (trustedCode && git && git.status !== 0 && !git.stderr?.includes("not a git repository")) {
    throw new Error(git.error?.message ?? (git.stderr?.trim() || `git exited with status ${git.status}`));
  }
  const codeOutsideGit = trustedCode && git !== undefined && git.status !== 0;
  const workspaceRoot = resuming || codeOutsideGit ? undefined
    : trustedCode && inheritedWorkspace !== undefined ? inheritedWorkspace ?? undefined : findWorkspaceRoot(env, cwd);
  const repoRoot = git?.status === 0 ? git.stdout.trim() : trustedCode && !resuming ? realpathSync(cwd) : cwd;
  const corral = codeOutsideGit ? undefined : values.corral !== undefined ? resolve(cwd, values.corral) : workspaceRoot ? "corral-next" : undefined;
  const dataRoot = buildDataRoot(values["data-dir"], env, cwd);
  const managed = !resuming && values.headless === true && values.id !== undefined && env.CORRAL_PI_MANAGED_BUILD === "1";
  if (values.profile !== undefined && (!workspaceRoot || !corral)) throw new Error(PROFILE_WORKSPACE_REQUIRED);
  if (managed && trustedCode && (!workspaceRoot || codeOutsideGit)) {
    throw new Error("Daemon Code requires a Git checkout in a Corral workspace");
  }
  const profile = resuming ? null : values["profile-file"] !== undefined ? launchProfileFile(resolve(cwd, values["profile-file"]))
    : corral && workspaceRoot ? requirePiProfile(values.profile !== undefined ? resolveProfile(corral, workspaceRoot, { name: values.profile })
      : !managed ? resolveProfile(corral, workspaceRoot, { startup: "terminal" }) : null) : null;
  let project = values.project;
  if (project === undefined && workspaceRoot && corral) {
    try {
      const projects = corralConfigValue(corral, workspaceRoot, "projects") as Record<string, { path?: string }> | null;
      project = projects ? Object.entries(projects).find(([, entry]) =>
        typeof entry?.path === "string" && resolvedRepo(resolve(workspaceRoot, entry.path)) === repoRoot)?.[0] : undefined;
    } catch (error) {
      // Model-only terminal sessions can still start without a local engine binary.
      if (managed || values.profile !== undefined || !(error instanceof Error) || error.message !== PROFILE_WORKSPACE_REQUIRED) throw error;
    }
  }
  const flags = mergeProfileFlags(profile, values);
  // Native daemon launches keep the historical implicit route when no profile or model is set.
  const route = managed ? modelSettings(flags) : modelSettings(flags, "startup");
  const settings = readBuildSettings({ workspaceRoot }, profile, route.provider && route.model ? { provider: route.provider, model: route.model } : undefined);
  return {
    launch: { version: 1, assets, dataRoot, repoRoot, here: trustedCode || values.here === true,
      ...(trustedCode ? { trustedCode: true } : {}),
      ...route, ...(corral ? { corral } : { bare: true }),
      ...(workspaceRoot ? { workspaceRoot } : {}), ...(corral && project ? { project } : {}),
      ...(values.name ? { name: values.name } : {}), ...(resuming ? { resume } : {}), ...(profile ? { profile } : {}), settings },
    local: { startupFlags: values, ...(trustedCode && !resuming ? { codeCwd: realpathSync(cwd) } : {}), headless: values.headless === true || !process.stdin.isTTY, ...(values.plan ? { plan: true } : {}),
      ...(values.id !== undefined ? { id: values.id } : {}),
      ...(values.socket ? { socket: resolve(cwd, values.socket) } : {}) },
  };
}

export function bindBuildResume(launch: BuildLaunchOptions, record: BuildSessionRecord): BuildLaunchOptions {
  if ((launch.trustedCode === true) !== (record.trustedCode === true)) {
    throw new Error(`Session ${record.id} is a ${record.trustedCode ? "trusted Code" : "Build"} session; resume it with \`corral-pi ${record.trustedCode ? "code" : "build"} --resume ${record.id}\`.`);
  }
  // A pre-route record must use the transcript selection, never a model from today's flags or workspace.
  const snapshot = record.profile_snapshot === undefined ? undefined : ResolvedProfileSchema.safeParse(record.profile_snapshot);
  if (snapshot && !snapshot.success) throw new Error("The build session's recorded profile is invalid");
  const profile = requirePiProfile(snapshot?.data);
  const noFallback = launch.noFallback === true || record.route?.noFallback === true;
  const fallback = launch.noFallback === true ? undefined : record.route?.fallback;
  return {
    ...launch, ...(record.route ?? { provider: undefined, model: undefined }),
    ...(noFallback ? { noFallback: true } : {}),
    fallback,
    repoRoot: record.repoRoot, workspaceRoot: record.workspaceRoot, project: record.project,
    here: record.here, bare: record.bare, corral: record.bare ? undefined : launch.corral ?? "corral-next",
    profile, settings: readBuildSettings(record, profile, record.route),
  };
}
