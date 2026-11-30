import { execFile, execFileSync, type ExecFileSyncOptionsWithStringEncoding } from "node:child_process";
import { closeSync, constants, fstatSync, lstatSync, openSync, readlinkSync, readSync, realpathSync, statSync, watch, type BigIntStats, type FSWatcher } from "node:fs";
import { basename, dirname, join } from "node:path";
import { promisify } from "node:util";
import { comparisonArgs, type Comparison } from "../ui/panels-git.ts";
import type { PanelFile } from "../ui/panels-view.ts";

const execute = promisify(execFile);
const same = (a: BigIntStats, b: BigIntStats) => a.dev === b.dev && a.ino === b.ino;
const changed = () => new Error("ACP checkout identity changed");
const readEnv = () => ({ PATH: process.env.PATH, LC_ALL: "C", GIT_CONFIG_NOSYSTEM: "1", GIT_CONFIG_GLOBAL: "/dev/null",
  GIT_ATTR_NOSYSTEM: "1", GIT_ALLOW_PROTOCOL: "", GIT_NO_LAZY_FETCH: "1", GIT_NO_REPLACE_OBJECTS: "1", GIT_TERMINAL_PROMPT: "0" });
const gitOptions = ["--no-optional-locks", "--literal-pathspecs", "-c", "core.fsmonitor=false", "-c", "diff.ignoreSubmodules=all",
  "-c", "status.submoduleSummary=false"];
const READ_LIMIT = 256 * 1024, UNTRACKED_COUNTED = 100, UNTRACKED_BYTES = 4 * 1024 * 1024;
const untrackedUnavailable = () => new Error("Untracked path is no longer a regular file inside the checkout.");
const fdPath = (fd: number) => `/proc/self/fd/${fd}`;
class UntrackedWalkChanged extends Error {}
type UntrackedRead = (path: string, limit: number) => { bytes?: Buffer; mode: bigint };

/** The only path lookup allowed for untracked contents. Missing bytes mean over budget. */
function readUntracked(root: string, rootFd: number, path: string, limit: number, afterOpenParent?: (path: string) => void): ReturnType<UntrackedRead> {
  const parts = path.split("/"), leaf = parts.pop()!;
  if ([...parts, leaf].some(part => !part || part === "." || part === ".." || part.includes("\0"))) throw untrackedUnavailable();
  const opened: { fd: number; name: string; expected: string }[] = [];
  let dir = rootFd, expected = root;
  try {
    for (const part of parts) {
      // O_NOFOLLOW only protects the last component, so open precisely one at a time.
      const name = `${fdPath(dir)}/${part}`;
      dir = openSync(name, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_DIRECTORY);
      expected = join(expected, part);
      opened.push({ fd: dir, name, expected });
    }
    afterOpenParent?.(path);
    const name = `${fdPath(dir)}/${leaf}`, listed = lstatSync(name, { bigint: true });
    if (!listed.isFile()) throw untrackedUnavailable();
    // Nonblocking in case the regular file is replaced by a FIFO between lstat and open.
    const fd = openSync(name, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
    opened.push({ fd, name, expected: join(expected, leaf) });
    const stat = fstatSync(fd, { bigint: true });
    if (!stat.isFile() || !same(listed, stat)) throw untrackedUnavailable();
    if (stat.size > limit) return { mode: stat.mode };
    const bytes = Buffer.allocUnsafe(Number(stat.size));
    let offset = 0;
    while (offset < bytes.length) {
      const read = readSync(fd, bytes, offset, bytes.length - offset, offset);
      if (!read) break;
      offset += read;
    }
    return { bytes: bytes.subarray(0, offset), mode: stat.mode };
  } catch { throw untrackedUnavailable(); }
  finally {
    try {
      // Verify every edge of the held walk, even on error or size omission. A directory moved
      // out and back entirely within the read can go undetected, but the descriptors read the same inodes.
      if (readlinkSync(fdPath(rootFd)) !== root) throw changed();
      for (const { fd, name, expected } of opened) {
        if (!same(fstatSync(fd, { bigint: true }), lstatSync(name, { bigint: true })) || readlinkSync(fdPath(fd)) !== expected) throw changed();
      }
    } catch { throw new UntrackedWalkChanged(); }
    finally { for (const { fd } of opened.reverse()) closeSync(fd); }
  }
}

const binary = (bytes: Buffer) => bytes.subarray(0, 8000).includes(0);
const endsWithNewline = (bytes: Buffer) => bytes.at(-1) === 0x0a;
function countLines(bytes: Buffer) {
  let lines = bytes.length && !endsWithNewline(bytes) ? 1 : 0;
  for (const byte of bytes) if (byte === 0x0a) lines++;
  return lines;
}

function untrackedStats(read: UntrackedRead, files: readonly PanelFile[], signal: AbortSignal) {
  const rows = new Map<string, { added: number | null; removed: number | null }>();
  let remaining = UNTRACKED_BYTES, counted = 0;
  for (const file of files) {
    if (signal.aborted || counted >= UNTRACKED_COUNTED) break;
    if (file.status !== "??") continue;
    let bytes: Buffer | undefined;
    try { ({ bytes } = read(file.path, Math.min(READ_LIMIT, remaining))); }
    catch (error) {
      if (error instanceof UntrackedWalkChanged) throw error;
      continue; // Preserve the listed row, but without counts for a refused file.
    }
    if (!bytes) continue;
    counted++;
    remaining -= bytes.length;
    rows.set(file.path, binary(bytes) ? { added: null, removed: null } : { added: countLines(bytes), removed: 0 });
  }
  return rows;
}

const escapes: Record<string, string> = { "\x07": "\\a", "\b": "\\b", "\t": "\\t", "\n": "\\n", "\v": "\\v", "\f": "\\f", "\r": "\\r", '"': '\\"', "\\": "\\\\" };
function quotePath(path: string) {
  // Match Git's default C quoting, including octal escapes for non-ASCII UTF-8 bytes.
  const bytes = Buffer.from(path).toString("latin1");
  const quoted = bytes.replace(/[\x00-\x1f"\\\x7f-\xff]/g, byte => escapes[byte] ?? `\\${byte.charCodeAt(0).toString(8).padStart(3, "0")}`);
  return bytes === quoted ? path : `"${quoted}"`;
}

const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
function untrackedPatch(path: string, { bytes, mode }: ReturnType<UntrackedRead>) {
  const from = quotePath(`a/${path}`), to = quotePath(`b/${path}`);
  const header = `diff --git ${from} ${to}\nnew file mode ${mode & 0o111n ? "100755" : "100644"}\n`;
  // Use the existing boundedPatch overflow contract so the client shows its usual truncation notice.
  const tooLarge = () => Object.assign(new Error("Untracked patch exceeds the read limit"), {
    code: "ERR_CHILD_PROCESS_STDIO_MAXBUFFER", stdout: header,
  });
  if (!bytes) throw tooLarge();
  const binaryPatch = `${header}Binary files /dev/null and ${to} differ\n`;
  if (binary(bytes)) return binaryPatch;
  if (!bytes.length) return header;
  let text: string;
  try { text = utf8.decode(bytes); }
  catch { return binaryPatch; }
  const lines = countLines(bytes);
  const tail = endsWithNewline(bytes) ? "" : "\n\\ No newline at end of file\n";
  const tab = to.includes(" ") && !to.startsWith('"') ? "\t" : "";
  const hunk = `${header}--- /dev/null\n+++ ${to}${tab}\n@@ -0,0 +1${lines === 1 ? "" : `,${lines}`} @@\n`;
  if (Buffer.byteLength(hunk) + bytes.length + lines + tail.length > READ_LIMIT) throw tooLarge();
  const body = `+${text.replaceAll("\n", "\n+")}`;
  return `${hunk}${tail ? body + tail : body.slice(0, -1)}`;
}

/** Capture the worktree, its Git dir, and shared refs/objects before handing the tree to the provider. */
export function pinAcpChanges(root: string, base: string, expectedRoot: BigIntStats,
  testHooks?: { afterOpenUntrackedParent?(path: string): void }) {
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
    const rootFd = pins.get(root)!.fd;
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
    // Untracked reads use only held directory descriptors. Git can canonicalize the descriptor
    // root back to a pathname. Asynchronous watches supplement the before/after identity checks,
    // but can miss a root swap-and-restore between those checks.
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

    const git = async (args: readonly string[], signal: AbortSignal) =>
      (await execute("git", [...gitOptions, ...args], { ...command, env: pinnedEnv, maxBuffer: READ_LIMIT, signal })).stdout;
    // The outer request also verifies identity, but don't touch a closed (possibly reused)
    // descriptor if the reader was shut down while awaiting the Git enumeration.
    const read: UntrackedRead = (path, limit) => readUntracked(root, rootFd, path, limit, testHooks?.afterOpenUntrackedParent);
    const checkedRead = <T>(run: () => T) => {
      verify();
      try { return run(); }
      catch (error) {
        // The outer verified request maps an invalid pin to acp_unavailable, with no partial data.
        if (error instanceof UntrackedWalkChanged) invalid = true;
        throw error;
      } finally { verify(); }
    };
    return {
      root, base, verify, git, close,
      async untrackedStats(files: readonly PanelFile[], signal: AbortSignal) {
        return checkedRead(() => untrackedStats(read, files, signal));
      },
      async readPatch(file: PanelFile, signal: AbortSignal, comparison: Comparison, base?: string) {
        if (file.status === "??") {
          signal.throwIfAborted();
          return checkedRead(() => untrackedPatch(file.path, read(file.path, READ_LIMIT)));
        }
        // Git treats an index entry behind a leading symlink as missing, but does not use our descriptor walk.
        const diff = ["diff", "--no-color", "--no-ext-diff", "--no-textconv"];
        const compare = comparison === "session" || comparison === "all" ? base ? [base] : ["--cached"] : comparisonArgs(comparison);
        const paths = file.originalPath ? [file.originalPath, file.path] : [file.path];
        return await git([...diff, "--find-renames", ...compare, "--", ...paths], signal) || "No changes in this comparison.";
      },
    };
  } catch (error) { close(); throw error; }
}
