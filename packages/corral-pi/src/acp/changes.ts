import { execFile, execFileSync, type ExecFileSyncOptionsWithStringEncoding } from "node:child_process";
import { closeSync, constants, fstatSync, lstatSync, openSync, realpathSync, statSync, watch, type BigIntStats, type FSWatcher } from "node:fs";
import { lstat } from "node:fs/promises";
import { basename, dirname, join } from "node:path";
import { promisify } from "node:util";
import { comparisonArgs, untrackedStats, type Comparison } from "../ui/panels-git.ts";
import type { PanelFile } from "../ui/panels-view.ts";

const execute = promisify(execFile);
const same = (a: BigIntStats, b: BigIntStats) => a.dev === b.dev && a.ino === b.ino;
const changed = () => new Error("ACP checkout identity changed");
const readEnv = () => ({ PATH: process.env.PATH, LC_ALL: "C", GIT_CONFIG_NOSYSTEM: "1", GIT_CONFIG_GLOBAL: "/dev/null",
  GIT_ATTR_NOSYSTEM: "1", GIT_ALLOW_PROTOCOL: "", GIT_NO_LAZY_FETCH: "1", GIT_NO_REPLACE_OBJECTS: "1", GIT_TERMINAL_PROMPT: "0" });
const gitOptions = ["--no-optional-locks", "--literal-pathspecs", "-c", "core.fsmonitor=false", "-c", "diff.ignoreSubmodules=all",
  "-c", "status.submoduleSummary=false"];

/** Capture the worktree, its Git dir, and shared refs/objects before handing the tree to the provider. */
export function pinAcpChanges(root: string, base: string, expectedRoot: BigIntStats) {
  if (process.platform !== "linux") throw changed(); // No traversable directory descriptor path on other platforms.
  const pins = new Map<string, { fd: number; path: string; identity: BigIntStats }>();
  const watchers: FSWatcher[] = [];
  let invalid = false, closed = false;
  const close = () => {
    if (closed) return;
    closed = true;
    for (const watcher of watchers) watcher.close();
    for (const pin of pins.values()) closeSync(pin.fd);
  };
  const pin = (directory: string) => {
    const canonical = realpathSync(directory);
    const existing = pins.get(canonical);
    if (existing) return existing.path;
    const fd = openSync(canonical, constants.O_RDONLY | constants.O_DIRECTORY | constants.O_NOFOLLOW);
    try {
      const identity = fstatSync(fd, { bigint: true }), path = `/proc/${process.pid}/fd/${fd}`;
      if (!same(identity, statSync(path, { bigint: true }))) throw changed();
      pins.set(canonical, { fd, path, identity });
      return path;
    } catch (error) { closeSync(fd); throw error; }
  };
  try {
    const workTree = pin(root);
    if (realpathSync(root) !== root || !same(statSync(workTree, { bigint: true }), expectedRoot)) throw changed();
    const env = { ...readEnv(), GIT_CEILING_DIRECTORIES: dirname(root) };
    const command = { cwd: workTree, encoding: "utf8" as const, timeout: 3000 };
    const discover: ExecFileSyncOptionsWithStringEncoding = { ...command, maxBuffer: 32 * 1024, stdio: ["ignore", "pipe", "pipe"] };
    const [top, admin, common] = execFileSync("git", [...gitOptions, "rev-parse", "--path-format=absolute",
      "--show-toplevel", "--absolute-git-dir", "--git-common-dir"], { ...discover, env }).trimEnd().split("\n");
    if (top !== root || !admin || !common) throw changed();
    const pinnedEnv = { ...env, GIT_DIR: pin(admin), GIT_COMMON_DIR: pin(common), GIT_WORK_TREE: workTree };
    const gitMarker = join(root, ".git"), marker = lstatSync(gitMarker, { bigint: true });
    if (!marker.isDirectory() && !marker.isFile()) throw changed();
    const verify = () => {
      if (closed || invalid) throw changed();
      for (const [directory, { identity }] of pins) {
        if (realpathSync(directory) !== directory || !same(lstatSync(directory, { bigint: true }), identity)) throw changed();
      }
      const observed = lstatSync(gitMarker, { bigint: true });
      if (!same(marker, observed) || marker.isFile() && marker.ctimeNs !== observed.ctimeNs) throw changed();
    };
    // Git canonicalizes some descriptor paths internally. Watch for namespace moves as well
    // as verifying dev/ino on both sides of each read. Watch delivery is asynchronous: this
    // reduces, but cannot eliminate, the window for a swap-and-restore before verification.
    const watched = new Map<string, Set<string>>();
    for (const target of [...pins.keys(), gitMarker]) {
      for (let path = target; dirname(path) !== path; path = dirname(path)) {
        const parent = dirname(path), names = watched.get(parent) ?? new Set<string>();
        names.add(basename(path));
        watched.set(parent, names);
      }
    }
    for (const [parent, names] of watched) {
      const watcher = watch(parent, { persistent: false }, (event, path) => {
        if (event === "rename" && (path === null || names.has(path))) invalid = true;
      });
      watcher.on("error", () => { invalid = true; });
      watchers.push(watcher);
    }
    verify();
    // Verify that the child can use the descriptor paths, including the common object store.
    if (execFileSync("git", [...gitOptions, "rev-parse", "--verify", `${base}^{commit}`],
      { ...discover, env: pinnedEnv }).trimEnd() !== base) throw changed();
    verify();

    const git = async (args: readonly string[], signal: AbortSignal, different = false) => {
      try {
        return (await execute("git", [...gitOptions, ...args], { ...command, env: pinnedEnv, maxBuffer: 256 * 1024, signal })).stdout;
      } catch (error) {
        if (different && error instanceof Error && "code" in error && error.code === 1 &&
            "stdout" in error && typeof error.stdout === "string") return error.stdout;
        throw error;
      }
    };
    return {
      root, base, verify, git, close,
      untrackedStats: (files: readonly PanelFile[], signal: AbortSignal) => untrackedStats(workTree, files, signal),
      async readPatch(file: PanelFile, signal: AbortSignal, comparison: Comparison, base?: string) {
        const diff = ["diff", "--no-color", "--no-ext-diff", "--no-textconv"];
        if (file.status === "??") {
          if ((await lstat(join(workTree, file.path))).isDirectory()) return "Directory entry; choose an individual file.";
          return await git([...diff, "--no-index", "--", "/dev/null", file.path], signal, true) || "Empty new file.";
        }
        const compare = comparison === "session" || comparison === "all" ? base ? [base] : ["--cached"] : comparisonArgs(comparison);
        const paths = file.originalPath ? [file.originalPath, file.path] : [file.path];
        return await git([...diff, "--find-renames", ...compare, "--", ...paths], signal) || "No changes in this comparison.";
      },
    };
  } catch (error) { close(); throw error; }
}
