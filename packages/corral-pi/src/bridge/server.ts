import { chmodSync, lstatSync, mkdirSync, unlinkSync } from "node:fs";
import { createConnection, createServer, type Socket } from "node:net";
import { dirname } from "node:path";

import type { RemoteHandler, RemoteRegistry } from "../host/remote/registry.ts";
import { utf8Prefix } from "../roles/assistant/owner-action.ts";
import { parseManifestSubmitInput } from "./attachment-manifest.ts";
import type { BridgeEvent, EventLog, EventPage } from "./events.ts";
import { FrameInvalid, FrameTooLarge, LineReader } from "./framing.ts";
import {
  BRIDGE_VERSION, BridgeRefusal, EVENT_PAGE_BYTES, FRAME_MAX_BYTES, INPUT_REPLY_MS, MAX_IN_FLIGHT, SESSION_PART_MAX,
  type AnswerInput, type Command, type ReminderAdmission, type RequestFrame, type RewindInput, type SessionInput,
  type SubmitResult, type WorkerReminder, frameId, isBuiltinCommand, parseAnswer, parseFrame, parseQueueLimit,
  parseQueueWithdraw, parseRewind, parseSeq, parseSubmitInput, parseTurn, parseWorkerReminder,
} from "./protocol.ts";

export interface BridgeHandlers {
  hello(): Record<string, unknown>;
  state(): Record<string, unknown>;
  submit(input: SessionInput, requestId: string): Promise<SubmitResult>;
  remindWorker?(reminder: WorkerReminder): ReminderAdmission;
  submitAutomation?(input: SessionInput, requestId: string, nonce: unknown): Promise<SubmitResult>;
  retireAutomation?(): Promise<{ retired: boolean; reason?: string }>;
  answer(input: AnswerInput): Promise<Record<string, unknown>>;
  pause(): Promise<Record<string, unknown>>;
  resume(): Promise<Record<string, unknown>>;
  cancel(turn: number | undefined): Promise<Record<string, unknown>>;
  rewind(input: RewindInput): Promise<Record<string, unknown>>;
  /** Opt in to preserving the session when the owner moves a headless host to a terminal. */
  handoverWork?(stopBusy: boolean): readonly string[];
  shutdown(handover: boolean): void;
  queueState(limit: number): Record<string, unknown>;
  queueWithdraw(key: string): Record<string, unknown>;
  setModel(args: Record<string, unknown>): Promise<Record<string, unknown>>;
}

interface EventRing {
  since(seq: number, byteLimit: number): object;
  readonly compacting?: boolean;
  onAutomaticCompaction?(listener: () => void): () => void;
}

export interface BridgeServerOptions {
  readonly path: string;
  readonly sessionId: string;
  /** The host's own private launch directory, never supplied by a request. */
  readonly sessionDir?: string;
  readonly events: EventLog;
  readonly handlers?: BridgeHandlers;
  readonly liveEvents?: EventRing;
  readonly inputReplyMs?: number;
  /** A host without recovery authority must leave even an unreachable socket untouched. */
  readonly refuseExistingSocket?: boolean;
}

export interface BridgeServer {
  readonly path: string;
  /** Reserve the socket before opening the transcript, then answer requests once ready. */
  attach(handlers: BridgeHandlers, liveEvents: EventRing | undefined, remote?: RemoteRegistry): void;
  close(): Promise<void>;
}

function refusal(error: unknown): BridgeRefusal {
  return error instanceof BridgeRefusal ? error
    : new BridgeRefusal("host_error", error instanceof Error ? error.message.slice(0, 512) : "failed");
}

function detailedEvents(log: EventLog, seq: number): EventPage {
  const page = log.since(seq, SESSION_PART_MAX);
  const events: BridgeEvent[] = [];
  let bytes = Buffer.byteLength(JSON.stringify({ ...page, events, more: false }));
  for (const event of page.events) {
    const { seq, at, kind, ...payload } = event;
    const row = { ...payload, seq, at, kind, text: utf8Prefix(JSON.stringify(payload), 512) };
    const cost = Buffer.byteLength(JSON.stringify(row)) + Number(events.length > 0);
    if (bytes + cost > SESSION_PART_MAX) {
      if (!events.length) throw new BridgeRefusal("response_too_large", "one host event exceeds the detailed page bound");
      break;
    }
    events.push(row);
    bytes += cost;
  }
  return { ...page, events, next: events.at(-1)?.seq ?? seq, more: page.more || events.length < page.events.length };
}

function safeParse(line: string): unknown {
  try { return JSON.parse(line); } catch { return undefined; }
}

function socketStat(path: string) {
  try { return lstatSync(path); }
  catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
    return undefined;
  }
}

export function canConnect(path: string): Promise<boolean> {
  const { promise, resolve, reject } = Promise.withResolvers<boolean>();
  const socket = createConnection(path);
  socket.once("connect", () => { socket.destroy(); resolve(true); });
  socket.once("error", (error: NodeJS.ErrnoException) => {
    if (error.code === "ECONNREFUSED" || error.code === "ENOENT") resolve(false);
    else reject(error);
  });
  return promise;
}

export function preparePrivateDirectory(path: string): void {
  mkdirSync(path, { recursive: true, mode: 0o700 });
  const directory = lstatSync(path);
  if (!directory.isDirectory() || directory.uid !== process.getuid?.() || (directory.mode & 0o777) !== 0o700) {
    throw new Error(`session socket directory must be owned by this user and have mode 0700: ${path}`);
  }
}

async function prepareSocket(path: string, liveError: Error, refuseExisting = false): Promise<void> {
  preparePrivateDirectory(dirname(path));
  const uid = process.getuid?.();
  const old = socketStat(path);
  if (!old) return;
  if (refuseExisting) throw liveError;
  if (!old.isSocket() || old.uid !== uid) throw new Error(`not an owned Unix socket: ${path}`);
  // A live listener may still be starting up; connection alone is enough to leave it intact.
  if (await canConnect(path)) throw liveError;
  const current = socketStat(path);
  if (!current) return;
  if (current.ino !== old.ino || current.dev !== old.dev) throw liveError;
  unlinkSync(path);
}

export class BridgeSocketLive extends Error {}

export async function startBridge(options: BridgeServerOptions): Promise<BridgeServer> {
  const liveError = new BridgeSocketLive(`session already live; corral stop ${options.sessionId}`);
  await prepareSocket(options.path, liveError, options.refuseExistingSocket);
  let handlers = options.handlers;
  let liveEvents = options.liveEvents;
  let remote: RemoteRegistry | undefined;
  const resolveCommand = (name: string): Command | RemoteHandler | undefined =>
    isBuiltinCommand(name) ? name : remote?.get(name);
  const sockets = new Set<Socket>();
  let handoverInstance = crypto.randomUUID();
  let shuttingDown = false;
  let handingOver = false;

  const reply = (socket: Socket, id: string | null, body: Record<string, unknown>) => {
    if (socket.destroyed) return;
    const head = { version: BRIDGE_VERSION, id };
    let text = JSON.stringify({ ...head, ...body });
    if (Buffer.byteLength(text) + 1 > FRAME_MAX_BYTES) {
      text = JSON.stringify({ ...head, ok: false, error: { code: "response_too_large",
        reason: `frames are at most ${FRAME_MAX_BYTES} bytes` } });
    }
    socket.write(`${text}\n`);
  };
  const refuse = (socket: Socket, id: string | null, { code, reason }: BridgeRefusal, close = false) => {
    reply(socket, id, { ok: false, error: { code, reason } });
    if (close) socket.end();
  };

  const inputSettles = (request: Record<string, unknown>, outcome: Promise<SubmitResult>) => {
    void outcome.then(
      settled => options.events.emit("input_settled", { ...request, ...settled }),
      error => {
        const { code, reason } = refusal(error);
        options.events.emit("input_settled", { ...request, error: { code, reason } });
      },
    );
  };

  const submit = async (host: BridgeHandlers, frame: Pick<RequestFrame, "id" | "args">,
    mode?: "manifest" | "automation"): Promise<Record<string, unknown>> => {
    const automation = mode === "automation";
    const input = mode === "manifest"
      ? parseManifestSubmitInput(frame.args, options.sessionDir)
      : parseSubmitInput(frame.args);
    const identity = { request_id: frame.id, input: input.inputId ?? frame.id };
    const request = { ...identity, origin: input.origin, busy_policy: input.busyPolicy };
    if (automation) {
      // Unlike an ordinary submission, a firing must report a definite admission, not park or poll.
      const result = await (host.submitAutomation?.(input, frame.id, frame.args.nonce)
        ?? Promise.resolve<SubmitResult>({ disposition: "rejected", reason: "unbound_automation" }));
      options.events.emit("input", { ...request, ...result });
      return { ...identity, ...result };
    }
    const pending = Symbol("pending");
    const deadline = Promise.withResolvers<typeof pending>();
    const timer = setTimeout(() => deadline.resolve(pending), options.inputReplyMs ?? INPUT_REPLY_MS);
    // An automatic compaction can block this prompt's own preflight. Release the
    // caller with the existing pending result so it can read status and send more.
    const unwatch = input.origin === "owner" && !liveEvents?.compacting
      ? liveEvents?.onAutomaticCompaction?.(() => deadline.resolve(pending)) : undefined;
    // Enter the ordering point before handling the next frame in this same socket read.
    const outcome = (async () => host.submit(input, frame.id))();
    const result = await Promise.race([outcome, deadline.promise]).finally(() => {
      clearTimeout(timer);
      unwatch?.();
    });
    if (result === pending) {
      options.events.emit("input", { ...request, disposition: "pending" });
      inputSettles(request, outcome);
      return { ...identity, disposition: "pending", reason: "preflight_pending" };
    }
    options.events.emit("input", { ...request, ...result });
    return { ...identity, ...result };
  };

  const run = async (frame: RequestFrame<Command | RemoteHandler>): Promise<object> => {
    const host = handlers;
    if (!host) throw new BridgeRefusal("starting", "the session is starting");
    if (handingOver && frame.command !== "hello" && frame.command !== "get_state" && frame.command !== "shutdown"
        && frame.command !== "events_since" && frame.command !== "live_since" && frame.command !== "watch_since"
        && frame.command !== "queue_state") {
      throw new BridgeRefusal("shutting_down", "the session is moving to a terminal");
    }
    switch (frame.command) {
      case "hello": {
        const hello = host.hello();
        return { ...hello, ...(host.handoverWork ? { handover_instance: handoverInstance } : {}),
          ...(hello.role === "build" && liveEvents ? { watch_since: true } : {}) };
      }
      case "get_state": return host.state();
      case "submit_input": return submit(host, frame);
      case "submit_input_manifest": return submit(host, frame, "manifest");
      case "remind_worker": {
        const reminder = parseWorkerReminder(frame.args);
        const identity = { request_id: frame.id, input: reminder.inputId };
        const request = { ...identity, origin: "auto", busy_policy: "prompt" };
        // The engine holds the board writer lock. This handler must reserve or refuse here, never await a transition.
        const admission = shuttingDown ? { disposition: "rejected", reason: "host_not_ready" }
          : host.remindWorker?.(reminder) ?? { disposition: "rejected", reason: "not_worker" };
        if ("settlement" in admission) {
          const result = { disposition: "pending", reason: "preflight_pending" };
          options.events.emit("input", { ...request, ...result });
          inputSettles(request, admission.settlement);
          return { ...identity, ...result };
        }
        options.events.emit("input", { ...request, ...admission });
        return { ...identity, ...admission };
      }
      case "submit_automation_v2": return submit(host, frame, "automation");
      case "retire_automation": return host.retireAutomation?.() ?? { retired: false, reason: "unbound_automation" };
      case "answer": return host.answer(parseAnswer(frame.args));
      case "pause": return host.pause();
      case "resume": return host.resume();
      case "cancel": return { request_id: frame.id, ...(await host.cancel(parseTurn(frame.args))) };
      case "rewind": return host.rewind(parseRewind(frame.args));
      case "queue_state": return host.queueState(parseQueueLimit(frame.args));
      case "queue_withdraw": return host.queueWithdraw(parseQueueWithdraw(frame.args));
      case "set_model": return host.setModel(frame.args);
      case "events_since": {
        const seq = parseSeq(frame.args);
        return frame.args.detail === true ? detailedEvents(options.events, seq) : options.events.since(seq, EVENT_PAGE_BYTES);
      }
      case "live_since": {
        const seq = parseSeq(frame.args);
        if (!liveEvents) throw new BridgeRefusal("live_unavailable", "the session has no live event stream");
        return { ...liveEvents.since(seq, EVENT_PAGE_BYTES) };
      }
      case "watch_since": {
        const lifecycleSeq = parseSeq(frame.args, "lifecycle"), liveSeq = parseSeq(frame.args, "live");
        if (!liveEvents) throw new BridgeRefusal("live_unavailable", "the session has no live event stream");
        // The app only uses the lifecycle cursor and gap. Keep the same paging rules without
        // spending the shared frame on lifecycle events. Both reads belong to this attachment.
        const { last, next, gap } = options.events.since(lifecycleSeq, EVENT_PAGE_BYTES);
        const header = { hello: host.hello(), instance: handoverInstance, lifecycle: { last, next, gap } };
        const liveBytes = Math.min(EVENT_PAGE_BYTES, FRAME_MAX_BYTES - 256 - Buffer.byteLength(JSON.stringify(header)));
        return { ...header, live: liveEvents.since(liveSeq, liveBytes) };
      }
      case "handover_check":
      case "handover":
      case "shutdown": {
        // Distinct commands fail safely even if an older host rebound the socket since hello.
        const handover = frame.command !== "shutdown";
        if (handover) {
          if (!host.handoverWork || frame.args.instance !== handoverInstance) {
            throw new BridgeRefusal("handover_changed", "the host changed or does not support terminal handover");
          }
          if (host.state().mode !== "headless") {
            throw new BridgeRefusal("handover_mode", "only a headless host can move to a terminal");
          }
          if (shuttingDown) throw new BridgeRefusal("shutting_down", "the host is already stopping");
          // Check and close admission in the same synchronous dispatch. In particular,
          // the app may have started a turn after the terminal last read get_state.
          const checkOnly = frame.command === "handover_check";
          const stopBusy = !checkOnly && frame.args.stop_busy === true;
          const work = host.handoverWork(stopBusy);
          if (checkOnly || work.length && !stopBusy) return { work };
          handingOver = true;
        }
        if (!shuttingDown) {
          shuttingDown = true;
          setImmediate(() => host.shutdown(handover));
        }
        return { shutting_down: true };
      }
      default: return frame.command(frame.args);
    }
  };

  const handle = async (socket: Socket, line: string) => {
    const value = safeParse(line);
    let frame: RequestFrame<Command | RemoteHandler>;
    try { frame = parseFrame(value, resolveCommand); }
    catch (error) { refuse(socket, frameId(value), refusal(error), true); return; }
    try {
      const result = await run(frame);
      if (typeof frame.command !== "function") {
        reply(socket, frame.id, { ok: true, result });
        return;
      }
      if (socket.destroyed) return;
      const text = JSON.stringify(result);
      if (text === undefined) throw new BridgeRefusal("host_error", "remote result is not JSON");
      if (Buffer.byteLength(text) > SESSION_PART_MAX) {
        throw new BridgeRefusal("response_too_large", `session parts are at most ${SESSION_PART_MAX} bytes`);
      }
      // The bounded result and the at-most-80-byte ID leave room for the envelope in a host frame.
      socket.write(`{"version":${BRIDGE_VERSION},"id":${JSON.stringify(frame.id)},"ok":true,"result":${text}}\n`);
    } catch (error) { refuse(socket, frame.id, refusal(error)); }
  };

  const server = createServer(socket => {
    sockets.add(socket);
    socket.on("close", () => sockets.delete(socket));
    socket.on("error", () => socket.destroy());
    const reader = new LineReader(FRAME_MAX_BYTES);
    let inFlight = 0;
    socket.on("data", (chunk: Buffer) => {
      let lines: string[];
      try { lines = reader.push(chunk); }
      catch (error) {
        const code = error instanceof FrameTooLarge || error instanceof FrameInvalid ? error.code : "bad_frame";
        refuse(socket, null, new BridgeRefusal(code, error instanceof Error ? error.message : "unreadable"), true);
        socket.removeAllListeners("data");
        return;
      }
      for (const line of lines) {
        if (inFlight >= MAX_IN_FLIGHT) {
          refuse(socket, frameId(safeParse(line)), new BridgeRefusal("busy", `at most ${MAX_IN_FLIGHT} requests in flight`));
          continue;
        }
        inFlight++;
        void handle(socket, line).finally(() => inFlight--);
      }
    });
  });

  const listening = Promise.withResolvers<void>();
  server.once("error", (error: NodeJS.ErrnoException) => listening.reject(error.code === "EADDRINUSE" ? liveError : error));
  server.listen(options.path, () => {
    try { chmodSync(options.path, 0o600); listening.resolve(); }
    catch (error) { server.close(); listening.reject(error); }
  });
  await listening.promise;

  let closed: Promise<void> | undefined;
  return {
    path: options.path,
    attach(next, live, registry) {
      handoverInstance = crypto.randomUUID();
      handlers = next;
      liveEvents = live;
      remote = registry;
    },
    close() {
      if (closed) return closed;
      const { promise, resolve } = Promise.withResolvers<void>();
      closed = promise;
      for (const socket of sockets) socket.destroy();
      server.close(() => resolve());
      return closed;
    },
  };
}
