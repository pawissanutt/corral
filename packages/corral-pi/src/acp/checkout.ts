import { lstatSync, mkdirSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { checkLandingEnvironment } from "../build/fast-forward.ts";
import { createSessionRecord, saveFreshSession } from "../build/session-store.ts";
import type { BuildSessionRecord } from "../build/types.ts";
import { prepareCodeCheckout, prepareWorktree } from "../build/worktree.ts";
import { BuildCheckoutBusy, buildGitDir, buildWriterLease } from "../host/build-writer.ts";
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
    if (checkout.here) {
      lease = buildWriterLease(cwd, true);
      const direct = role === "code" ? checkSource() : prepareWorktree(cwd, draft.name, true, task?.fd);
      save(direct);
      worktree = direct.worktree;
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
      lease = buildWriterLease(worktree, true);
    }
    const writer = lease;
    const pinned = lstatSync(worktree, { bigint: true });
    return {
      cwd: worktree,
      reserveWriter() {
        const observed = lstatSync(worktree, { bigint: true });
        if (realpathSync(worktree) !== worktree || observed.dev !== pinned.dev || observed.ino !== pinned.ino) throw invalid();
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
