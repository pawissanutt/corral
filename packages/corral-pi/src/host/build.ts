import { spawnSync } from "node:child_process";
import { closeSync, constants, existsSync, fstatSync, openSync, realpathSync, statSync, writeSync } from "node:fs";
import { join, resolve } from "node:path";
import { buildIsRunning, errorMessage, hasOwnerMessage, inspectBuildCleanup, pruneBuildSession, pruneBuilds, removeBuild } from "../build/cleanup.ts";
import { bindBuildResume, buildDataRoot, parseBuildFlags, parsePruneFlags, type LocalBuildOptions } from "../build/launch.ts";
import { createSession, loadSession, saveSession, sessionDir } from "../build/session-store.ts";
import { readBuildSettings } from "../build/settings.ts";
import { prepareCodeCheckout, prepareWorktree } from "../build/worktree.ts";
import type { BuildContext, BuildLaunchOptions, BuildRoute, BuildSessionRecord } from "../build/types.ts";
import { mergeProfileFlags, modelSettings, RemovedModelOption, workspaceSettings, type HostConfig } from "./config.ts";
import { profileSettings } from "./resolved-profile.ts";
import { pickWorkspaceStartup } from "./startup-preference.ts";
import { runHost } from "./main.ts";
import { sendCodeLaunch, serializeCodeSeed, type CodeBootstrap, type CodeHandoffRequest, type CodeLaunch } from "./code-handoff.ts";
import { headlessEnabled } from "./headless.ts";
import { readSessionRecord } from "./session-record.ts";
import { resolveStartupModel, StartupModelRequired } from "./startup-model.ts";
import { taskWriterLock } from "./worktree-writer.ts";
import { buildWriterLease } from "./build-writer.ts";
import { BridgeSocketLive } from "../bridge/server.ts";
import { buildSocket, takeOverFromTerminal, takeOverHeadlessHost, TakeoverRefused } from "./takeover.ts";

/** A refused launch or resume: the error's message keeps the code and detail; `what` and `fix` are what the owner reads. */
class LaunchRefused extends Error {
  constructor(message: string, readonly what: string, readonly fix: string) { super(message); }
}

class BuildResumeRefused extends LaunchRefused {
  readonly code = "build_resume_refused";
  constructor(record: BuildSessionRecord, reason: string, what: string, fix: string) {
    super(`build_resume_refused: ${record.worktree}: ${reason}`, `Build ${record.id} cannot resume: ${what}`, fix);
  }
}

const startCommand = "corral-pi build";
type BuildCommand = "build" | "code";
const resumeCommand = (id: string, command: BuildCommand = "build", dataRoot?: string) => {
  const directory = dataRoot && dataRoot !== buildDataRoot(undefined) ? ` --data-dir '${dataRoot.replaceAll("'", "'\"'\"'")}'` : "";
  return `\`corral-pi ${command} --resume ${id}${directory}\``;
};

/** Verify the recorded checkout before opening its transcript or binding any tools. */
export function validateBuildResume(record: BuildSessionRecord): void {
  const command = record.trustedCode ? "code" : "build";
  if (record.harness === "acp") throw new LaunchRefused("ACP resume unavailable",
    `Session ${record.id} belongs to ACP and cannot be resumed by Pi.`, "Keep the existing checkout and start a separate session.");
  const resume = resumeCommand(record.id, command);
  if (record.bare && record.repository === false) {
    if (!statSync(record.worktree, { throwIfNoEntry: false })?.isDirectory()) throw new BuildResumeRefused(record, "session directory is missing",
      `${record.worktree} is no longer a directory.`, `Restore that directory, then run ${resume}.`);
    return;
  }
  const commonDirectory = (path: string): string => {
    const result = spawnSync("git", ["-C", path, "rev-parse", "--git-common-dir"], { encoding: "utf8" });
    if (result.error || result.status !== 0) {
      const detail = result.stderr?.trim() || result.error?.message || `exit ${result.status}`;
      throw new BuildResumeRefused(record, `cannot read Git common directory for ${path}: ${detail}`,
        `Git cannot read ${path} (${detail}).`, `Check that ${path} still exists and is a Git checkout, then run ${resume}.`);
    }
    try { return realpathSync(resolve(path, result.stdout.trim())); }
    catch (error) {
      const detail = error instanceof Error ? error.message : String(error);
      throw new BuildResumeRefused(record, `cannot resolve Git common directory for ${path}: ${detail}`,
        `Git cannot resolve the repository of ${path} (${detail}).`, `Check that ${path} still exists and is a Git checkout, then run ${resume}.`);
    }
  };
  const expected = commonDirectory(record.repoRoot);
  const observed = commonDirectory(record.worktree);
  if (observed !== expected) {
    throw new BuildResumeRefused(record, `Git common directory differs: expected ${expected}, found ${observed}`,
      `${record.worktree} now belongs to a different Git repository than ${record.repoRoot}.`,
      `Put the build's worktree back at that path, or start a new session with \`corral-pi ${command}\`.`);
  }
  if (record.trustedCode) {
    const top = spawnSync("git", ["-C", record.worktree, "rev-parse", "--show-toplevel"], { encoding: "utf8" });
    if (top.status !== 0 || top.stdout.trim() !== record.repoRoot) {
      throw new BuildResumeRefused(record, "checkout root differs", `${record.worktree} is not inside the recorded checkout.`,
        `Restore the checkout at ${record.repoRoot}, then run ${resume}.`);
    }
  }
  if (record.here) return;
  const result = spawnSync("git", ["-C", record.worktree, "symbolic-ref", "--quiet", "--short", "HEAD"], { encoding: "utf8" });
  if (result.error || result.status !== 0 && result.status !== 1) {
    const detail = result.stderr?.trim() || result.error?.message || `exit ${result.status}`;
    throw new BuildResumeRefused(record, `cannot read checked-out branch: ${detail}`,
      `Git cannot read the branch checked out in ${record.worktree} (${detail}).`, `Check that worktree, then run ${resume}.`);
  }
  const branch = result.status === 0 ? result.stdout.trim() : null;
  if (!record.branch || branch !== record.branch) {
    const found = branch ? `branch ${branch}` : "a detached HEAD";
    throw new BuildResumeRefused(record, `branch differs: expected ${record.branch ?? "a recorded build branch"}, found ${branch ?? "detached HEAD"}`,
      record.branch ? `${record.worktree} has ${found} checked out, not ${record.branch}.` : `${record.worktree} has no recorded build branch.`,
      record.branch ? `Run \`git -C ${record.worktree} switch ${record.branch}\`, then ${resume}.` : `Start a new session with \`corral-pi ${command}\`.`);
  }
}

/** Read-only checks safe to repeat before handover and after the old host exits. */
function prepareBuildResume(launch: BuildLaunchOptions, record: BuildSessionRecord, command: BuildCommand): BuildLaunchOptions {
  if (record.cleaned) throw new Error(`Build ${record.id} no longer has a worktree; its conversation is retained`);
  validateBuildResume(record);
  if (!record.sessionFile || !statSync(record.sessionFile, { throwIfNoEntry: false })?.isFile()) {
    throw new LaunchRefused("The build session has no recorded transcript to resume", `Build ${record.id} has no available recorded conversation.`,
      `Restore its transcript or start a new session with \`corral-pi ${command}\`.`);
  }
  try {
    // Match Pi's r+ open without parsing or modifying the active transcript.
    const fd = openSync(record.sessionFile, constants.O_RDWR | constants.O_NONBLOCK);
    try { if (!fstatSync(fd).isFile()) throw new Error("the recorded conversation is not a regular file"); }
    finally { closeSync(fd); }
  } catch (error) {
    throw new LaunchRefused(errorMessage(error), `Build ${record.id} cannot read and write its recorded conversation (${record.sessionFile}).`,
      "Restore read and write access before resuming.");
  }
  return bindBuildResume(launch, record);
}

/** Build the same rich-host configuration for a new build and an explicitly resumed one. */
export function buildHostConfig(launch: BuildLaunchOptions, record: BuildSessionRecord, assets: string, local: LocalBuildOptions): HostConfig {
  const dir = sessionDir(launch.dataRoot, record.id);
  const route = record.route ?? launch;
  const noFallback = launch.noFallback === true || record.route?.noFallback === true;
  const fallback = launch.noFallback === true ? undefined : route.fallback;
  const profile = record.profile_snapshot;
  const settings = workspaceSettings(record.workspaceRoot ?? record.repoRoot, "build", undefined, profileSettings(profile), !!record.workspaceRoot && !record.bare);
  // Trusted Code shares the Build host but is a separate in-place session mode.
  const capabilities = record.trustedCode
    ? { ...settings.capabilities, enabled: settings.capabilities.enabled.filter(ability => ability !== "checkpoints") }
    : settings.capabilities;
  return {
    identity: { store: "build", project: record.project ?? "", role: "build" },
    pane: "", cwd: record.worktree, root: record.workspaceRoot ?? record.repoRoot, corral: launch.corral ?? "", assets,
    sessionDir: join(dir, "sessions"), runtimeDir: join(dir, "runtime"), ui: "rich",
    ...settings, capabilities,
    ...(profile ? { profile } : {}),
    local: { dir, id: record.id, socket: local.socket ?? buildSocket(launch.dataRoot, record), headless: local.headless },
    provider: route.provider, model: route.model,
    effort: route.effort, fallback,
    ...(noFallback ? { noFallback: true } : {}),
    aws: route.aws,
    ...(local.plan ? { planMode: true } : {}),
  };
}

/** The two lines a stopped launch prints: what happened, then the command or action that fixes it. */
function refusalLines(error: unknown, resume: string | undefined, verb: BuildCommand): readonly [string, string] {
  if (error instanceof LaunchRefused || error instanceof TakeoverRefused) return [error.what, error.fix];
  if (resume && error instanceof BridgeSocketLive) return [`Session ${resume} was opened elsewhere before this resume could bind its socket.`,
    "Continue in the app or the other terminal, or stop it there and try again."];
  if (error instanceof StartupModelRequired) return [`corral-pi ${verb} stopped: ${error.message}`,
    "Set a startup profile in the workspace or pass an explicit --model."];
  const message = error instanceof Error ? error.message : String(error);
  const command = `corral-pi ${verb}`;
  return [`${command} stopped: ${message}`, resume ? `Run ${resumeCommand(resume, verb)} to try again.`
    : `See \`${command} --help\`.`];
}

/** Ordinary quit runs after the TUI restores the terminal, possibly from inside the worktree. */
function quitLines(dataRoot: string, fallback: BuildSessionRecord): readonly string[] {
  let record: BuildSessionRecord;
  try { record = loadSession(dataRoot, fallback.id); }
  catch (error) {
    return [`Build ${fallback.name} cleanup refused: ${errorMessage(error)}`];
  }
  if (record.trustedCode) return [`Code ${record.name} stopped. Work stays in ${record.worktree}.`,
    `Resume it with ${resumeCommand(record.id, "code", dataRoot)}.`];
  if (!record.here && record.repository !== false && record.exit?.choice !== "keep") {
    try {
      const landed = !!record.exit?.landed;
      const hasMessage = hasOwnerMessage(dataRoot, record);
      if (!hasMessage || landed) {
        const plan = inspectBuildCleanup(record);
        if (!("reason" in plan) && plan.worktree) return [`Build ${record.name}: ${removeBuild(dataRoot, record, plan, !hasMessage)}`];
      }
    } catch (error) {
      return [`Build ${record.name} cleanup refused: ${errorMessage(error)}`];
    }
  }
  const where = `${record.worktree}${record.repository === false ? " (outside Git)" : ` on ${record.branch ? `branch ${record.branch}` : "a detached HEAD"}`}`;
  if (!record.exit || record.exit.choice !== "keep" && !record.exit.landed) {
    return [`Build ${record.name} stopped without an exit; its work stays in ${where}.`,
      `Resume it with ${resumeCommand(record.id)}, then choose an exit with /finish.`];
  }
  if (record.exit.choice === "keep") return [`Build ${record.name} is kept in ${where}.`, `Resume it with ${resumeCommand(record.id)}.`];
  return [];
}

export async function buildCommand(argv: readonly string[], assets: string, command: BuildCommand = "build",
  bootstrap?: CodeBootstrap): Promise<void> {
  let resume: string | undefined;
  let writerLock: Awaited<ReturnType<typeof taskWriterLock>>;
  let checkoutLock: ReturnType<typeof buildWriterLease> | undefined;
  const closeWriters = () => { try { checkoutLock?.close(); } finally { writerLock?.close(); } };
  let cleanupOwnsLock = false;
  try {
    const prune = command === "build" ? parsePruneFlags(argv) : undefined;
    if (prune) {
      if (prune.session) {
        const result = await pruneBuildSession(prune.dataRoot, prune.session, prune.dryRun);
        if (prune.json) process.stdout.write(`${JSON.stringify(result)}\n`);
        else for (const line of result.lines) process.stdout.write(`${line}\n`);
      } else await pruneBuilds(prune.dataRoot, prune.dryRun, line => process.stdout.write(`${line}\n`));
      return;
    }
    const parsed = parseBuildFlags(argv, assets, process.env, process.cwd(), command, bootstrap?.workspaceRoot);
    let { launch } = parsed;
    let { local } = parsed;
    resume = launch.resume;
    const workspace = launch.workspaceRoot && launch.corral ? { root: launch.workspaceRoot, corral: launch.corral } : undefined;
    const headless = local.headless || !process.stdout.isTTY;
    if (!resume && !headless && workspace && !launch.profile && !launch.model && !launch.provider) {
      const profile = await pickWorkspaceStartup(workspace.root, workspace.corral);
      if (profile === null) return;
      if (profile) launch = { ...launch, ...modelSettings(mergeProfileFlags(profile, local.startupFlags ?? {}), "startup"), profile };
    }
    if (!resume && launch.provider === "llama.cpp") {
      throw new LaunchRefused("Local inference is unavailable in a build session", "Local inference (llama.cpp) is unavailable in a build session.",
        `Choose another provider with \`corral-pi ${command} --provider <provider>\`.`);
    }
    let record: BuildSessionRecord;
    if (launch.resume) {
      const id = launch.resume;
      try { record = loadSession(launch.dataRoot, id); }
      catch (error) {
        const detail = error instanceof Error ? error.message : String(error);
        throw new LaunchRefused(detail, `Build ${id} cannot resume: its session record is missing or unreadable (${detail}).`,
          `Use a recorded session id with ${resumeCommand("<id>", command)}, or start a new one with \`corral-pi ${command}\`.`);
      }
      if (record.harness === "acp") validateBuildResume(record);
      if ((launch.trustedCode === true) !== (record.trustedCode === true)) {
        const savedCommand = record.trustedCode ? "code" : "build";
        const message = `Session ${id} is a ${record.trustedCode ? "trusted Code" : "Build"} session.`;
        throw new LaunchRefused(message, message, `Resume it with ${resumeCommand(id, savedCommand, launch.dataRoot)}.`);
      }
      if (await buildIsRunning(launch.dataRoot, record)) {
        if (local.headless || !process.stdout.isTTY) throw new Error(`Build ${id} is already running`);
        if (bootstrap?.resumeStopped) throw new LaunchRefused("session reopened during handoff",
          `Code ${id} reopened before this terminal could resume it.`, "Continue where it is running, or resume it again to try a new takeover.");
        const socket = buildSocket(launch.dataRoot, record);
        if (local.socket && local.socket !== socket) {
          throw new LaunchRefused("handover socket differs", `Session ${id} must hand over on its existing socket.`,
            `Omit --socket and run ${resumeCommand(id, command, launch.dataRoot)}.`);
        }
        if (!await takeOverFromTerminal(launch.dataRoot, record, () => {
          // Read the current destination and its settings without loading the live transcript.
          const destination = loadSession(launch.dataRoot, id);
          if (buildSocket(launch.dataRoot, destination) !== socket) throw new LaunchRefused("handover socket changed",
            `Session ${id}'s recorded socket changed during resume.`, `Run ${resumeCommand(id, command, launch.dataRoot)} again.`);
          buildHostConfig(prepareBuildResume(launch, destination, command), destination, assets, local);
        })) {
          process.stdout.write(`Session ${id} was left running.\n`);
          return;
        }
        try { record = loadSession(launch.dataRoot, id); }
        catch (error) {
          throw new LaunchRefused(errorMessage(error), `Session ${id} stopped, but its record is missing or unreadable (${errorMessage(error)}).`,
            `Check the session in the app, or start a new one with \`corral-pi ${command}\`.`);
        }
        local = { ...local, socket };
      }
      launch = prepareBuildResume(launch, record, command);
    } else {
      const assertNewId = (id: string) => {
        if (existsSync(join(sessionDir(launch.dataRoot, id), "session.json"))) {
          throw new LaunchRefused("Build id already recorded", `Build ${id} already has a session record.`,
            `Run ${resumeCommand(id, command)} to reopen it, or choose a new id.`);
        }
      };
      if (local.id) assertNewId(local.id);
      const choice = await resolveStartupModel({ ...launch, role: "build", headless, workspace,
        ...(launch.bare ? { modelsPath: join(launch.dataRoot, "models.json") } : {}),
      });
      if (!choice) return;
      launch = { ...launch, ...choice, settings: readBuildSettings(launch, launch.profile, choice) };
      const draft = { ...createSession({ ...launch, ...choice }, { worktree: launch.repoRoot, branch: null, base: null }, local.id),
        ...(launch.profile ? { profile_snapshot: launch.profile, profile: launch.profile.name, profile_digest: launch.profile.digest } : {}) };
      assertNewId(draft.id);
      writerLock = await taskWriterLock(launch.repoRoot, launch.corral, launch.workspaceRoot);
      try {
        if (local.codeCwd) record = { ...draft, ...prepareCodeCheckout(launch.repoRoot, local.codeCwd) };
        else if (launch.bare) {
          const repository = spawnSync("git", ["-C", launch.repoRoot, "rev-parse", "--show-toplevel"], { encoding: "utf8" });
          if (repository.status !== 0) {
            if (!repository.stderr?.includes("not a git repository")) throw new Error(repository.error?.message ?? repository.stderr.trim());
            record = { ...draft, here: true, repository: false };
          } else {
            const branch = spawnSync("git", ["-C", launch.repoRoot, "symbolic-ref", "--quiet", "--short", "HEAD"], { encoding: "utf8" });
            if (branch.status !== 0 && branch.status !== 1) throw new Error(branch.error?.message ?? branch.stderr.trim());
            record = { ...draft, ...prepareWorktree(launch.repoRoot, draft.name, launch.here, writerLock?.fd), repository: true,
              baseBranch: branch.status === 0 ? branch.stdout.trim() : null };
          }
        } else record = { ...draft, ...prepareWorktree(launch.repoRoot, draft.name, launch.here, writerLock?.fd) };
      }
      catch (error) {
        if (launch.trustedCode) throw error;
        const detail = error instanceof Error ? error.message : String(error);
        const taken = /^Build (worktree|branch) already exists: (.*)$/.exec(detail);
        throw new LaunchRefused(detail, taken ? `A build ${taken[1]} already exists: ${taken[2]}.` : `The build worktree could not be created: ${detail}.`,
          taken ? `Choose another name with \`${startCommand} --name <name>\`, or resume the existing build.`
            : `Fix that Git error, or work in the checkout itself with \`${startCommand} --here\`.`);
      }
    }
    const dir = sessionDir(launch.dataRoot, record.id);
    const config = buildHostConfig(launch, record, assets, local);
    writerLock ??= await taskWriterLock(record.worktree, launch.corral, record.workspaceRoot);
    if (record.repository !== false) checkoutLock = buildWriterLease(record.worktree);
    record = { ...record, socket: config.local.socket, pid: process.pid };
    // Even a failed new launch may have prepared a checkout that needs a record for recovery.
    if (!resume) saveSession(launch.dataRoot, record, true);
    const publishResume = resume ? () => {
      // Keep historical billing metadata until the host has migrated the transcript's provider
      // alias. A failed resume must not erase the information needed by the next attempt.
      const previousRoute = readSessionRecord(dir).route as (BuildRoute & { connection?: unknown }) | undefined;
      const legacyRoute = previousRoute?.provider === "anthropic" && previousRoute.connection === "anthropic-api" ? previousRoute : undefined;
      saveSession(launch.dataRoot, legacyRoute ? { ...record, route: legacyRoute } : record);
    } : undefined;
    const build: BuildContext = { session: record, settings: launch.settings, dir, corral: launch.corral ?? "", writerFd: writerLock?.fd };
    const prepareHandoff = bootstrap && record.trustedCode && !local.headless && !headlessEnabled(config.capabilities)
      ? async (request: CodeHandoffRequest, activeModel: string, effort: string): Promise<CodeLaunch | undefined> => {
        const args = ["--data-dir", launch.dataRoot];
        if (request.kind === "resume") {
          const checkTarget = () => {
            const target = loadSession(launch.dataRoot, request.id);
            if (target.id === record.id || !target.trustedCode) throw new Error("Choose another trusted Code session with a recorded conversation.");
            buildHostConfig(prepareBuildResume(launch, target, "code"), target, assets, local);
            // Check the ACP fence before giving up the current Code session. New host
            // admission still takes its own lifetime lease after the supervisor handoff.
            if (target.repository !== false) buildWriterLease(target.worktree).close();
            return target;
          };
          let target = checkTarget();
          if (await buildIsRunning(launch.dataRoot, target)) {
            if (!request.takeover) throw new Error("That Code session just reopened. Pick it again to resume it here.");
            const socket = buildSocket(launch.dataRoot, target);
            if (!await takeOverHeadlessHost(launch.dataRoot, target, request.takeover, () => {
              if (buildSocket(launch.dataRoot, checkTarget()) !== socket) throw new Error("The Code session's recorded socket changed. Pick it again.");
            })) {
              request.takeover.say(`Code ${target.id} was left running.`);
              return;
            }
            target = checkTarget();
          }
          args.push("--resume", target.id);
          return { cwd: target.worktree, args, resumeStopped: true };
        }
        if (config.corral && config.corral !== "corral-next") args.push("--corral", config.corral);
        if (config.profile && record.workspaceRoot) args.push("--profile", config.profile.name);
        if (config.noFallback) args.push("--no-fallback");
        args.push("--model", activeModel, "--effort", effort);
        if (config.identity.project) args.push("--project", config.identity.project);
        if (config.aws) args.push("--aws-profile", config.aws.profile, "--aws-region", config.aws.region);
        if (!config.noFallback) for (const fallback of config.fallback ?? []) {
          const selector = `${fallback.provider}/${fallback.model}`;
          if (selector !== activeModel) args.push("--fallback", selector);
        }
        return { cwd: config.cwd, args, draft: request.draft, workspaceRoot: record.workspaceRoot ?? null,
          seed: request.seed ? serializeCodeSeed(request.seed, request.draft) : undefined };
      } : undefined;
    let handingOff = false;
    // Pi ends an ordinary quit with process.exit(0); this prints after the terminal is restored.
    const session = record;
    process.on("exit", code => {
      try {
        if (code !== 0 || handingOff) return;
        const lines = quitLines(launch.dataRoot, session);
        if (lines.length) writeSync(process.stdout.fd, `${lines.join("\n")}\n`);
      } finally { closeWriters(); }
    });
    cleanupOwnsLock = true;
    // After a herdr restart, the restored pane reopens this session as the owner would.
    const herdrResume = ["corral-pi", command, "--resume", record.id, "--data-dir", launch.dataRoot,
      ...(launch.corral && launch.corral !== "corral-next" ? ["--corral", launch.corral] : []),
      ...(config.noFallback ? ["--no-fallback"] : [])];
    await runHost(config, { build, publishResume, codeBootstrap: bootstrap, prepareHandoff, herdrResume, commitHandoff: async next => {
      await sendCodeLaunch(next);
      handingOff = true;
    }, onHandover: () => { handingOff = true; } });
  } catch (error) {
    if (error instanceof RemovedModelOption) throw error;
    process.stderr.write(`${refusalLines(error, resume, command).join("\n")}\n`);
    process.exit(2);
  } finally {
    if (!cleanupOwnsLock) closeWriters();
  }
}

