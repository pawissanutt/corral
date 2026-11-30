import { createConnection } from "node:net";
import { createInterface, type Interface } from "node:readline";
import { sessionDir } from "../build/session-store.ts";
import type { BuildSessionRecord } from "../build/types.ts";
import { errorMessage } from "../build/cleanup.ts";
import { LineReader } from "../bridge/framing.ts";
import { BRIDGE_VERSION, FRAME_MAX_BYTES } from "../bridge/protocol.ts";
import { canConnect } from "../bridge/server.ts";
import { sessionSocket } from "./config.ts";

export class TakeoverRefused extends Error {
  constructor(readonly what: string, readonly fix: string) { super(`${what}\n${fix}`); }
}

export interface TakeoverUI {
  decide(work: readonly string[]): Promise<"wait" | "stop" | "leave">;
  say(line: string): void;
  readonly cancelled?: AbortSignal;
}

export function buildSocket(dataRoot: string, record: BuildSessionRecord): string {
  return record.socket ?? sessionSocket(sessionDir(dataRoot, record.id), process.env);
}

function request(path: string, command: string, args: Record<string, unknown> = {}): Promise<Record<string, unknown>> {
  const { promise, resolve, reject } = Promise.withResolvers<Record<string, unknown>>();
  const socket = createConnection(path);
  const reader = new LineReader(FRAME_MAX_BYTES);
  const finish = (error: unknown, result?: Record<string, unknown>) => {
    clearTimeout(timer);
    socket.destroy();
    if (result) resolve(result); else reject(error);
  };
  const timer = setTimeout(() => finish(new Error(`${command}: timed out waiting for the host`)), 5_000);
  socket.once("connect", () => socket.write(`${JSON.stringify({ version: BRIDGE_VERSION, id: "takeover", command, args })}\n`));
  socket.on("data", chunk => {
    try {
      const [line] = reader.push(chunk);
      if (line === undefined) return;
      const reply = JSON.parse(line);
      if (reply?.version !== BRIDGE_VERSION || reply.id !== "takeover") throw new Error("unexpected bridge reply");
      if (reply.ok === true && reply.result && typeof reply.result === "object") finish(undefined, reply.result);
      else finish(new Error(`${reply.error?.code ?? "refused"}: ${reply.error?.reason ?? command}`));
    } catch (error) { finish(error); }
  });
  socket.once("error", error => finish(error));
  socket.once("close", () => finish(new Error(`${command}: the host socket closed`)));
  return promise;
}

async function inspectHost(dataRoot: string, record: BuildSessionRecord) {
  const socket = buildSocket(dataRoot, record);
  const hello = await request(socket, "hello");
  if (hello.session_id !== record.id || hello.role !== "build") throw new Error("the socket answers for a different session");
  const { mode } = await request(socket, "get_state");
  return { socket, mode, pid: hello.pid, instance: hello.handover_instance };
}

export async function canTakeOver(dataRoot: string, record: BuildSessionRecord): Promise<boolean> {
  const host = await inspectHost(dataRoot, record);
  return host.mode === "headless" && typeof host.instance === "string";
}

function alive(pid: number): boolean {
  try { process.kill(pid, 0); return true; }
  catch (error) { if ((error as NodeJS.ErrnoException).code === "ESRCH") return false; throw error; }
}

const sleep = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));

/** The bridge checks work and fences app input atomically. Surviving hosts from older installs are never sent shutdown. */
export async function takeOverHeadlessHost(dataRoot: string, record: BuildSessionRecord, ui: TakeoverUI,
  validateDestination?: () => void): Promise<boolean> {
  const label = `${record.trustedCode ? "Code" : "Build"} ${record.id}`;
  const retry = "Check the session in the app or its terminal, then try again.";
  let host: Awaited<ReturnType<typeof inspectHost>>;
  try { host = await inspectHost(dataRoot, record); }
  catch (error) { throw new TakeoverRefused(`${label} is already running, but its host could not be inspected (${errorMessage(error)}).`, retry); }
  if (host.mode === "interactive") throw new TakeoverRefused(`${label} is open in another terminal.`, "Continue there, or quit it there and resume it here.");
  if (host.mode !== "headless") throw new TakeoverRefused(`${label} has not attached to a host yet.`, retry);
  if (typeof host.instance !== "string") throw new TakeoverRefused(`${label}'s running host cannot safely hand over; an older host can remove an empty Build on quit.`,
    "Continue in the app, or stop it there and resume here if the session was kept.");
  const pid = host.pid;
  if (typeof pid !== "number" || !Number.isSafeInteger(pid) || pid <= 0) {
    throw new TakeoverRefused(`${label}'s running host did not report its process ID.`, retry);
  }
  const askHost = (command: "handover" | "handover_check", stopBusy = false) => request(host.socket, command,
    { instance: host.instance, stop_busy: stopBusy }).catch((error: unknown) => {
    throw new TakeoverRefused(`${label} could not hand over (${errorMessage(error)}).`, retry);
  });
  const workOf = (result: Record<string, unknown>): readonly string[] => {
    if (!Array.isArray(result.work) || !result.work.every(item => typeof item === "string")) {
      throw new TakeoverRefused(`${label} did not report its handover state.`, retry);
    }
    return result.work;
  };
  let waiting = false, stopBusy = false;
  for (;;) {
    if (ui.cancelled?.aborted) return false;
    // A read-only probe keeps Wait cheap and cannot stop the host before we recheck the destination.
    if (waiting && workOf(await askHost("handover_check")).length) {
      await sleep(250);
      continue;
    }
    if (ui.cancelled?.aborted) return false;
    validateDestination?.();
    // Work can start after an idle probe; the host still checks atomically before stopping.
    const result = await askHost("handover", stopBusy);
    if (result.shutting_down === true) break;
    const work = workOf(result);
    if (!work.length || stopBusy) throw new TakeoverRefused(`${label} did not acknowledge the handover.`, retry);
    if (!waiting) {
      const choice = await ui.decide(work);
      if (choice === "leave") return false;
      if (choice === "stop") { stopBusy = true; continue; }
      waiting = true;
      ui.say(`Waiting for ${label} to finish…${ui.cancelled ? " Ctrl-C leaves it running." : ""}`);
    }
    await sleep(250);
  }
  ui.say(`Opening ${label} here after its app host stops…`);
  const deadline = Date.now() + 15_000;
  while (alive(pid)) {
    if (Date.now() >= deadline) throw new TakeoverRefused(`${label}'s previous host did not exit within 15 s.`, retry);
    await sleep(50);
  }
  if (await canConnect(host.socket)) throw new TakeoverRefused(`${label} was reopened before this terminal could resume it.`, retry);
  return true;
}

/** Keep readline in ownership of Ctrl-C while asking or waiting, including under the Code supervisor. */
export async function takeOverFromTerminal(dataRoot: string, record: BuildSessionRecord, validateDestination: () => void): Promise<boolean> {
  const cancelled = new AbortController();
  let input: Interface | undefined;
  const say = (line: string) => process.stdout.write(`${line}\n`);
  try {
    return await takeOverHeadlessHost(dataRoot, record, { say, cancelled: cancelled.signal, async decide(work) {
      say(`This session is working in the app: ${work.join(", ")}.`);
      input = createInterface({ input: process.stdin, output: process.stdout, terminal: true,
        prompt: "[w]ait for it to finish, [s]top now and open here, or [l]eave it running? " });
      input.once("SIGINT", () => input?.close());
      input.once("close", () => cancelled.abort());
      // Don't break a for-await loop here: readline closes when its iterator returns.
      const lines = input[Symbol.asyncIterator]();
      input.prompt();
      for (;;) {
        const line = await lines.next();
        if (line.done) return "leave";
        const choice = line.value.trim().toLowerCase();
        if (choice === "w" || choice === "wait") return "wait";
        if (choice === "s" || choice === "stop") return "stop";
        if (choice === "l" || choice === "leave") return "leave";
        input.prompt();
      }
    } }, validateDestination);
  } finally { input?.close(); }
}
