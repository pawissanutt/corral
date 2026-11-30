import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import type { TaskDifficulty } from "./types.ts";

export type Run = (argv: readonly string[], options: {
  cwd: string;
  timeoutMs?: number;
  input?: string;
  /** Overrides for this child only; other environment variables are inherited. */
  env?: Readonly<NodeJS.ProcessEnv>;
  stdoutDigest?: "sha256";
  stdoutFd?: number;
  /** Additional checkout lease descriptors held by the caller through spawn. */
  leaseFds?: readonly number[];
  /** Consume stdout as bytes instead of collecting it; the result's stdout will be empty. */
  stdoutChunk?: (chunk: Buffer) => void;
}) => Promise<{ code: number; stdout: string; stderr: string }>;

const OUTPUT_LIMIT = 256 * 1024;

export function engineRun(executable: string, boundLeases: readonly number[] = []): Run {
  return async (argv, options) => {
    if (options.stdoutChunk && (options.stdoutDigest || options.stdoutFd !== undefined)) throw new Error("Choose one stdout consumer");
    const child = spawn(executable, [...argv], { cwd: options.cwd, shell: false,
      env: options.env && { ...process.env, ...options.env },
      stdio: ["pipe", options.stdoutFd ?? "pipe", "pipe", ...boundLeases, ...(options.leaseFds ?? [])] });
    const { promise, resolve, reject } = Promise.withResolvers<{ code: number; stdout: string; stderr: string }>();
    const stdout: Buffer[] = [], stderr: Buffer[] = [];
    const digest = options.stdoutDigest ? createHash(options.stdoutDigest) : undefined;
    let bytes = 0;
    let failure: string | undefined;
    const stop = (reason: string) => {
      failure ??= reason;
      child.kill("SIGKILL");
    };
    const timer = setTimeout(() => stop(`${executable} timed out after ${options.timeoutMs ?? 120_000} ms`), options.timeoutMs ?? 120_000);
    function collect(chunks: Buffer[], chunk: Buffer) {
      const allowed = Math.max(0, OUTPUT_LIMIT - bytes);
      bytes += chunk.byteLength;
      if (allowed) chunks.push(chunk.subarray(0, allowed));
      if (bytes > OUTPUT_LIMIT) stop(`${executable} exceeded the 256 KiB output limit`);
    }
    child.stdout?.on("data", (chunk: Buffer) => {
      if (digest) digest.update(chunk);
      else if (options.stdoutChunk) {
        if (failure) return;
        try { options.stdoutChunk(chunk); }
        catch { stop(`${executable} stdout consumer failed`); }
      } else collect(stdout, chunk);
    });
    child.stderr?.on("data", (chunk: Buffer) => collect(stderr, chunk));
    child.on("error", error => reject(new Error(`${executable}: ${error.message}`)));
    child.on("close", (code, signal) => {
      if (signal) failure ??= `${executable} terminated by ${signal}`;
      resolve({ code: failure ? (code || 1) : (code ?? 1), stdout: digest ? digest.digest("hex") : Buffer.concat(stdout).toString("utf8"),
        stderr: [Buffer.concat(stderr).toString("utf8").trim(), failure].filter(Boolean).join("\n") });
    });
    child.stdin?.on("error", error => { failure ??= `${executable} input failed: ${error.message}`; });
    child.stdin?.end(options.input);
    try { return await promise; }
    finally { clearTimeout(timer); }
  };
}

export function gitRun(writerFd?: number): Run { return engineRun("git", writerFd === undefined ? [] : [writerFd]); }

export async function checked(run: Run, argv: readonly string[], cwd: string): Promise<string> {
  const result = await run(argv, { cwd });
  if (result.code !== 0) throw new Error(result.stderr.trim() || result.stdout.trim() || `${argv.join(" ")} exited ${result.code}`);
  return result.stdout;
}

export async function json<T>(run: Run, argv: readonly string[], cwd: string, timeoutMs?: number): Promise<T> {
  return parseJson<T>(await run(argv, { cwd, ...(timeoutMs === undefined ? {} : { timeoutMs }) }), argv);
}

function parseJson<T>(result: Awaited<ReturnType<Run>>, argv: readonly string[]): T {
  if (result.code !== 0) throw new Error(result.stderr.trim() || result.stdout.trim() || `corral ${argv.join(" ")} exited ${result.code}`);
  try { return JSON.parse(result.stdout) as T; }
  catch { throw new Error(`corral ${argv.join(" ")} returned invalid JSON${result.stderr.trim() ? `: ${result.stderr.trim()}` : " (stderr was empty)"}`); }
}

export interface TaskStatusReadback { id: string; status: string }

/** Task fields used by the Build follow-on display. */
export interface TaskReadback extends TaskStatusReadback {
  title: string;
  project?: string | null;
  size?: string | null;
  difficulty?: TaskDifficulty | null;
  tags?: readonly string[];
  depends_on?: readonly string[];
  blocked?: { reason: string } | null;
}

export type BoardStatusRow = TaskReadback | TaskStatusReadback | { id: string; error: string };
// Mirrors corral-next's board-status request cap. The reply can be shorter due to its byte cap.
export const BOARD_STATUS_PAGE_SIZE = 100;
export class UnsupportedBoardStatus extends Error {}

function strings(value: unknown): boolean {
  return Array.isArray(value) && value.every(item => typeof item === "string");
}

function boardStatusRow(raw: unknown, id: string, statusOnly: boolean): BoardStatusRow {
  const row = raw as Partial<TaskReadback> & { error?: unknown } | null;
  if (row?.id === id) {
    if (typeof row.error === "string" && row.error) return { id, error: row.error };
    if (typeof row.status === "string" && row.status) {
      if (statusOnly) return { id, status: row.status };
      if (typeof row.title === "string" && [row.project, row.size, row.difficulty].every(value => value == null || typeof value === "string")
        && (row.tags === undefined || strings(row.tags)) && (row.depends_on === undefined || strings(row.depends_on))
        && (row.blocked == null || typeof row.blocked.reason === "string")) return row as TaskReadback;
    }
  }
  return { id, error: `Invalid board status reply for ${id}` };
}

export async function boardStatusPage(run: Run, cwd: string, ids: readonly string[], statusOnly: boolean): Promise<BoardStatusRow[]> {
  const argv = ["--root", cwd, "--json", "board-status", ...(statusOnly ? ["--status-only"] : []), "--", ...ids];
  const result = await run(argv, { cwd });
  // Released older binaries emit this Clap diagnostic; other failures are not a backward-compatibility signal.
  if (result.code === 1 && /^error: unrecognized subcommand 'board-status'(?:\r?\n|$)/.test(result.stderr)) throw new UnsupportedBoardStatus();
  const rows = parseJson<unknown>(result, argv);
  if (!Array.isArray(rows) || !rows.length || rows.length > ids.length) throw new Error("Invalid board status page from corral-next");
  return rows.map((row, index) => boardStatusRow(row, ids[index]!, statusOnly));
}

export async function legacyBoardStatus(run: Run, cwd: string, id: string, statusOnly: boolean): Promise<BoardStatusRow> {
  const response = await json<{ task?: unknown } | null>(run, ["--root", cwd, "--json", "show", "--", id], cwd);
  return boardStatusRow(response?.task, id, statusOnly);
}
