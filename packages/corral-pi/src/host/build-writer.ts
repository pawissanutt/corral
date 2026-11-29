import { spawnSync } from "node:child_process";
import { closeSync, constants, fsyncSync, fstatSync, lstatSync, openSync, realpathSync, unlinkSync, writeFileSync } from "node:fs";
import { isAbsolute, join } from "node:path";
import { tryWorktreeLock } from "./worktree-files.ts";

export class BuildCheckoutBusy extends Error {
  constructor() { super("ACP checkout has an active or unverified writer"); }
}

function present(path: string): boolean {
  try { lstatSync(path); return true; }
  catch (err) { if ((err as NodeJS.ErrnoException).code === "ENOENT") return false; throw err; }
}

/** Per-checkout Git metadata, not the common directory shared by linked worktrees. */
export function buildGitDir(cwd: string): string {
  const result = spawnSync("git", ["-C", cwd, "rev-parse", "--absolute-git-dir"], { encoding: "utf8" });
  const path = result.stdout?.trimEnd();
  if (result.status !== 0 || !path || !isAbsolute(path)) throw new Error("Cannot locate checkout Git metadata.");
  return realpathSync(path);
}

/** Pi keeps its existing shared writer behavior. An ACP child is an external writer:
 * require exclusive admission and leave a durable fence if host/child release is uncertain. */
export function buildWriterLease(cwd: string, exclusive = false) {
  const dir = buildGitDir(cwd);
  const lockPath = join(dir, "corral-build-writer.lock");
  const marker = join(dir, "corral-acp-writer");
  try { closeSync(openSync(lockPath, "wx", 0o600)); }
  catch (error) { if ((error as NodeJS.ErrnoException).code !== "EEXIST") throw error; }
  let lock;
  try { lock = tryWorktreeLock(lockPath, exclusive); }
  catch (error) { throw new BuildCheckoutBusy(); }
  try {
    if (present(marker)) throw new BuildCheckoutBusy();
    let own: ReturnType<typeof fstatSync> | undefined;
    const syncMarker = (act: () => void) => {
      lock.check();
      if (buildGitDir(cwd) !== dir) throw new Error("Checkout Git metadata changed.");
      const dirFd = openSync(dir, constants.O_RDONLY | constants.O_DIRECTORY | constants.O_NOFOLLOW);
      try { act(); fsyncSync(dirFd); }
      finally { closeSync(dirFd); }
    };
    return {
      fd: lock.fd,
      check: lock.check,
      close: lock.close,
      reserveAcpWriter(session: string, instance: string) {
        if (!exclusive || own) throw new Error("ACP checkout writer lease is not exclusive and fresh.");
        syncMarker(() => {
          const fd = openSync(marker, "wx", 0o600);
          try {
            own = fstatSync(fd);
            writeFileSync(fd, `${JSON.stringify({ version: 1, session, instance })}\n`);
            fsyncSync(fd);
          } finally { closeSync(fd); }
        });
      },
      // Only for provably unused checkouts. Stopping the owned process group
      // alone does not release checkout ownership.
      releaseUnusedAcpWriter() {
        if (!own) return;
        syncMarker(() => {
          const current = lstatSync(marker);
          if (current.dev !== own?.dev || current.ino !== own.ino || !current.isFile() || current.nlink !== 1) {
            throw new Error("ACP checkout writer marker changed identity.");
          }
          unlinkSync(marker);
        });
        own = undefined;
      },
    };
  } catch (error) {
    lock.close();
    throw error;
  }
}
