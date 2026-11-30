import { execFileSync } from "node:child_process";
import { lstatSync, mkdirSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { BridgeRefusal } from "../bridge/protocol.ts";
import { checkLandingEnvironment } from "../build/fast-forward.ts";
import { createSessionRecord, saveFreshSession } from "../build/session-store.ts";
import type { BuildSessionRecord } from "../build/types.ts";
import { prepareCodeCheckout, prepareWorktree } from "../build/worktree.ts";
import { BuildCheckoutBusy, buildGitDir, buildWriterLease } from "../host/build-writer.ts";
import { RemoteChanges } from "../host/remote/changes.ts";
import { RemoteRegistry } from "../host/remote/registry.ts";
import { taskWriterLock } from "../host/worktree-writer.ts";
import type { AcpHostSpec } from "./spec.ts";

class CheckoutRefused extends Error {}
const invalid = () => new CheckoutRefused("ACP checkout is not the approved Git checkout");

/** Prepare the approved checkout and preserve the existing Build record format. No inherited
 * task authority and no cleanup of Git paths on any failure. */
export async function prepareAcpCheckout(spec: AcpHostSpec) {
  const { checkout, instanceId, cwd, sessionId, role } = spec;
  if (!checkout || !instanceId || (role !== "build" && role !== "code")) throw invalid();
  let task: Awaited<ReturnType<typeof taskWriterLock>>;
  let lease: ReturnType<typeof buildWriterLease> | undefined;
  try {
    try { checkLandingEnvironment(); }
    catch { throw invalid(); }
    const before = lstatSync(cwd, { bigint: true });
    const admin = buildGitDir(cwd);
    const checkSource = () => {
      const observed = lstatSync(cwd, { bigint: true });
      if (!observed.isDirectory() || observed.dev !== before.dev || observed.ino !== before.ino ||
          realpathSync(cwd) !== cwd || buildGitDir(cwd) !== admin) throw invalid();
      const source = prepareCodeCheckout(cwd, cwd);
      if (source.repository !== true) throw invalid();
      return source;
    };
    try { checkSource(); }
    catch { throw invalid(); }
    try { task = await taskWriterLock(cwd, checkout.corral, checkout.workspace); }
    catch { throw new CheckoutRefused("ACP checkout ownership could not be verified"); }
    if (task && checkout.here) {
      // The board cannot treat a possibly orphaned ad hoc ACP agent as a bound task writer.
      throw new CheckoutRefused("ACP task checkout launches are not supported");
    }
    const source = checkSource();
    const launch = { repoRoot: cwd, workspaceRoot: checkout.workspace, project: checkout.project,
      name: checkout.name, here: checkout.here, ...(role === "code" ? { trustedCode: true as const } : {}) };
    const draft = createSessionRecord(launch, source, sessionId);
    const save = (prepared: Pick<BuildSessionRecord, "worktree" | "branch" | "base">) => {
      saveFreshSession(spec.dir, { ...draft, ...prepared, repository: true, harness: "acp",
        harnessProfile: spec.profile, role, pid: process.pid, socket: spec.socket, instanceId, cwd: prepared.worktree });
    };
    let worktree: string;
    let base: string | null;
    if (checkout.here) {
      lease = buildWriterLease(cwd, true);
      const direct = role === "code" ? checkSource() : prepareWorktree(cwd, draft.name, true, task?.fd);
      save(direct);
      worktree = direct.worktree;
      base = direct.base;
    } else {
      // A symlinked .worktrees can otherwise move Git's write outside the approved repo.
      const parent = join(cwd, ".worktrees");
      try { mkdirSync(parent); }
      catch (error) { if ((error as NodeJS.ErrnoException).code !== "EEXIST") throw error; }
      if (!lstatSync(parent).isDirectory() || realpathSync(parent) !== parent) throw invalid();
      const prepared = prepareWorktree(cwd, draft.name, false, task?.fd, save);
      worktree = prepared.worktree;
      if (realpathSync(worktree) !== worktree) throw invalid();
      const final = prepareCodeCheckout(worktree, worktree);
      if (final.repository !== true || final.branch !== prepared.branch || final.base !== prepared.base) throw invalid();
      base = final.base;
      lease = buildWriterLease(worktree, true);
    }
    const writer = lease;
    const pinned = lstatSync(worktree, { bigint: true });
    const gitDir = buildGitDir(worktree);
    const pinnedGit = lstatSync(gitDir, { bigint: true });
    const checkDirectory = () => {
      const observed = lstatSync(worktree, { bigint: true });
      if (realpathSync(worktree) !== worktree || observed.dev !== pinned.dev || observed.ino !== pinned.ino) throw invalid();
    };
    const readRoot = () => {
      checkLandingEnvironment();
      checkDirectory();
      const [root, admin] = execFileSync("git", ["rev-parse", "--show-toplevel", "--absolute-git-dir"], {
        cwd: worktree, encoding: "utf8", timeout: 3000, maxBuffer: 32 * 1024, stdio: ["ignore", "pipe", "pipe"],
      }).trimEnd().split("\n");
      if (root !== worktree || !admin || realpathSync(admin) !== gitDir) throw invalid();
      const observed = lstatSync(gitDir, { bigint: true });
      if (observed.dev !== pinnedGit.dev || observed.ino !== pinnedGit.ino) throw invalid();
      return worktree;
    };
    // An unborn branch cannot pin a comparison base. Do not let the reader
    // infer one from a commit the provider creates later.
    const changes = (() => {
      if (!base || !/^[a-f0-9]{40,64}$/.test(base)) return undefined;
      try { return { root: readRoot(), base, readRoot }; }
      catch { return undefined; }
    })();
    return {
      cwd: worktree,
      changes,
      reserveWriter() {
        checkDirectory();
        writer.reserveAcpWriter(sessionId, instanceId);
      },
      releaseUnusedWriter: () => writer.releaseUnusedAcpWriter(),
      close() { try { writer.close(); } finally { task?.close(); } },
    };
  } catch (error) {
    try { lease?.close(); } finally { task?.close(); }
    if (error instanceof BuildCheckoutBusy || error instanceof CheckoutRefused) throw error;
    if (error instanceof Error && /^Build (worktree|branch) already exists:/.test(error.message)) {
      throw new CheckoutRefused("ACP checkout already exists");
    }
    throw new CheckoutRefused("could not prepare ACP checkout");
  }
}

type CheckoutChanges = NonNullable<Awaited<ReturnType<typeof prepareAcpCheckout>>["changes"]>;
const checkoutUnavailable = () => new BridgeRefusal("acp_unavailable", "No verified ACP checkout changes are available");

/** No Pi project or candidate sources. RemoteChanges checks the held root even on
 * its own background samples, not just on requests routed through the bridge. */
export function acpCheckoutChanges(captured: CheckoutChanges, changed: () => void) {
  let available = true;
  let version = 0;
  const reader = new RemoteChanges({
    get cwd() {
      if (!available) throw checkoutUnavailable();
      try { return captured.readRoot(); }
      catch {
        available = false;
        reader.close();
        changed();
        throw checkoutUnavailable();
      }
    },
    defaultComparison: "session",
    bases: { get: root => root === captured.root ? captured.base : undefined, set: () => {} },
    children: () => [],
    changed() {
      if (version === reader.version) return;
      version = reader.version;
      changed();
    },
  });
  const methods = new RemoteRegistry();
  reader.register(methods);
  return {
    get available() { return available; },
    register(registry: RemoteRegistry, ready: () => boolean) {
      for (const name of ["changes", "change_file"]) {
        const run = methods.get(name);
        if (!run) throw new Error(`RemoteChanges is missing ${name}`);
        registry.register({ name, parse: args => {
          if (!ready() || !available) throw checkoutUnavailable();
          if (args.scope !== undefined && args.scope !== "bound") {
            throw new BridgeRefusal("bad_input", "ACP changes only read the held checkout");
          }
          return args;
        }, run: async args => {
          const value = await run(args);
          if (!ready() || !available || ("root" in value && value.root !== captured.root)) throw checkoutUnavailable();
          if (name === "changes" && "comparisons" in value && Array.isArray(value.comparisons)) {
            for (const comparison of value.comparisons) {
              if (comparison.id === "session") comparison.label = "Checkout changes";
            }
          }
          return value;
        } });
      }
    },
    close() { available = false; reader.close(); },
  };
}

export function refuseAcpCheckoutChanges(registry: RemoteRegistry) {
  for (const name of ["changes", "change_file"]) {
    registry.register({ name, parse: () => { throw checkoutUnavailable(); }, run: () => ({}) });
  }
}
