import { spawn } from "node:child_process";
import type { ChildProcessWithoutNullStreams } from "node:child_process";
import { readFileSync } from "node:fs";
import { setTimeout as delay } from "node:timers/promises";
import type { GroupAnchor } from "../extensions/jobs/group-anchor.ts";
import type { AcpWorkerBinding } from "./spec.ts";

// Node has no bun:ffi; load the Linux pidfd helper only inside Bun. A
// compiled Bun host uses the same helper as the managed jobs runner.
const isBun = process.versions.bun !== undefined;
const openBunGroupAnchor = isBun && process.platform === "linux"
  ? (await import("../extensions/jobs/group-anchor.ts")).openGroupAnchor : undefined;

export interface AcpTransportCallbacks {
  request?(method: string, params: unknown, id: string | number): unknown | Promise<unknown>;
  notification?(method: string, params: unknown): void | Promise<void>;
  /** Logical connection loss; await close() separately for shutdown verification. */
  onClose?(reason?: Error): void;
}

export interface AcpTransportStartOptions extends AcpTransportCallbacks {
  command: string;
  args: readonly string[];
  cwd: string;
  env?: NodeJS.ProcessEnv;
  binding?: AcpWorkerBinding;
}

export function workerEnvironment(binding: AcpWorkerBinding, inherited: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const bound = { CORRAL_NEXT_ROOT: binding.root, CORRAL_TASK: binding.task, CORRAL_RUN: binding.run,
    CORRAL_ACTOR: binding.actor };
  for (const [key, value] of Object.entries(bound)) {
    if (inherited[key] !== undefined && inherited[key] !== value) throw new Error("conflicting ACP worker binding environment");
  }
  return { ...Object.fromEntries(Object.entries(inherited).filter(([key]) => !key.startsWith("CORRAL_"))), ...bound };
}

export class AcpExecutableError extends Error {
  constructor() { super("ACP agent executable not found or not executable"); }
}

function executableError(error: unknown): AcpExecutableError | undefined {
  const code = (error as NodeJS.ErrnoException | undefined)?.code;
  return code === "ENOENT" || code === "ENOTDIR" || code === "EACCES" ? new AcpExecutableError() : undefined;
}

/** An agent replied with a JSON-RPC error. Its contents are never exposed. */
export class AcpRequestError extends Error {
  constructor() { super("ACP agent rejected the request"); }
}

/** Only these fixed JSON-RPC errors may be explicitly returned by client handlers. */
export class AcpResponseError extends Error {
  readonly code: -32601 | -32602;
  constructor(code: -32601 | -32602) {
    super("ACP client rejected the request");
    this.code = code;
  }
}

/** Inbound frame bound. */
const FRAME_BYTES = 1024 * 1024;
/** Outbound bound: a prompt may carry base64 image blocks. */
const OUTBOUND_FRAME_BYTES = 12 * 1024 * 1024;
const REQUEST_LIMIT = 32;
const CALLBACK_LIMIT = 64;
const WRITE_LIMIT = 64;
const WRITE_BYTES = OUTBOUND_FRAME_BYTES + 4 * (FRAME_BYTES + 1);
const WRITE_MS = 5_000;
const REAP_MS = 1_000;
const STDERR_SATURATION = 64 * 1024;
const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

type Id = string | number;
type JsonObject = Record<string, unknown>;
type Pending = {
  resolve(value: unknown): void;
  reject(error: Error): void;
  timer?: NodeJS.Timeout;
};
type Write = {
  frame: Buffer;
  resolve(): void;
  reject(error: Error): void;
  timer: NodeJS.Timeout;
};

function object(value: unknown): value is JsonObject {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function validId(value: unknown): value is Id {
  return typeof value === "string" || Number.isSafeInteger(value);
}

function encode(value: JsonObject): Buffer {
  let wire: string;
  try { wire = JSON.stringify(value); }
  catch { throw new Error("ACP message cannot be serialized"); }
  if (Buffer.byteLength(wire) > OUTBOUND_FRAME_BYTES) throw new Error("ACP outbound frame limit exceeded");
  return Buffer.from(wire + "\n");
}

function absent(error: unknown): boolean {
  return (error as NodeJS.ErrnoException | undefined)?.code === "ESRCH";
}

function procIdentity(pid: number): { parent: number; group: number; session: number; start: string } | undefined {
  try {
    const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
    const commEnd = stat.lastIndexOf(")");
    if (commEnd < 0 || !stat.startsWith(`${pid} (`)) return undefined;
    const fields = stat.slice(commEnd + 2).split(" ");
    const start = fields[19];
    if (!start || start === "0" || fields[0] === "Z" || fields[0] === "X") return undefined;
    return { parent: Number(fields[1]), group: Number(fields[2]), session: Number(fields[3]), start };
  } catch { return undefined; }
}

function bunGroupSignalingAvailable(): boolean {
  if (!openBunGroupAnchor) return false;
  // A signal-0 probe only. No ACP child is launched if the running kernel
  // cannot provide group-scoped pidfd signaling.
  const group = procIdentity(process.pid)?.group;
  if (group === undefined || !Number.isSafeInteger(group) || group < 1) return false;
  const start = procIdentity(group)?.start;
  if (!start) return false;
  try {
    const probe = openBunGroupAnchor(group, () => procIdentity(group)?.start === start);
    if (!probe) return false;
    probe.close();
    return true;
  } catch { return false; }
}

export class AcpTransport {
  static start(options: AcpTransportStartOptions, callbacks: AcpTransportCallbacks = options): AcpTransport {
    if (process.platform === "win32" || (isBun && !bunGroupSignalingAvailable())) {
      throw new Error("ACP owned process groups are unsupported in this environment");
    }
    let child: ChildProcessWithoutNullStreams;
    try {
      const env = options.binding ? workerEnvironment(options.binding, options.env ?? process.env) : { ...(options.env ?? process.env) };
      if (!options.binding) {
        // Interactive ACP sessions and probes do not have task authority.
        delete env.CORRAL_TASK;
        delete env.CORRAL_RUN;
        delete env.CORRAL_ACTOR;
        delete env.CORRAL_FRESH;
      }
      child = spawn(options.command, [...options.args], {
        cwd: options.cwd,
        env,
        shell: false,
        detached: true,
        stdio: ["pipe", "pipe", "pipe"],
      });
    } catch (error) { throw executableError(error) ?? new Error("ACP agent could not be spawned"); }
    return new AcpTransport(child, callbacks);
  }

  #frame = Buffer.allocUnsafe(FRAME_BYTES);
  #received = 0;
  #pending = new Map<number, Pending>();
  #nextId = 1;
  #inboundIds = new Set<Id>();
  #notifications = 0;
  #writes: Write[] = [];
  #queuedBytes = 0;
  #stderr = 0;
  #closed?: Error;
  #cleanup?: Promise<void>;
  #spawned = false;
  #exited = false;
  #anchor?: GroupAnchor;
  readonly #child: ChildProcessWithoutNullStreams;
  readonly #callbacks: AcpTransportCallbacks;

  /** An observation of the live owned leader, not proof of release after loss. */
  get agentIdentity(): { pid: number; pgid: number; start: string } | undefined {
    const pid = this.#child.pid;
    if (!this.#spawned || this.#leaderExited() || pid === undefined || pid < 2) return undefined;
    const identity = procIdentity(pid);
    if (identity?.parent === process.pid && identity.group === pid && identity.session === pid && /^\d+$/.test(identity.start)) {
      return { pid, pgid: pid, start: identity.start };
    }
  }

  private constructor(child: ChildProcessWithoutNullStreams, callbacks: AcpTransportCallbacks) {
    this.#child = child;
    this.#callbacks = callbacks;
    child.once("spawn", () => {
      this.#spawned = true;
      if (isBun) {
        const pid = child.pid;
        if (pid !== undefined && pid > 1 && !this.#leaderExited()) {
          const ownedIdentity = () => {
            const identity = procIdentity(pid);
            return identity?.parent === process.pid && identity.group === pid && identity.session === pid
              ? identity.start : undefined;
          };
          const start = ownedIdentity();
          if (start) {
            try { this.#anchor = openBunGroupAnchor?.(pid, () => !this.#leaderExited() && ownedIdentity() === start); }
            catch { /* handled as missing ownership below */ }
          }
        }
        if (!this.#anchor) {
          this.#stop(new Error("ACP owned process group could not be anchored"));
          return;
        }
      }
      this.#writeNext();
    });
    child.once("exit", () => {
      this.#exited = true;
      this.#stop(new Error("ACP agent exited"));
    });
    child.on("error", error => this.#stop((!this.#spawned ? executableError(error) : undefined) ?? new Error("ACP agent process failure")));
    child.stdout.on("data", (chunk: Buffer) => this.#receive(chunk));
    child.stdout.on("end", () => this.#stop(new Error(this.#received
      ? "ACP agent ended with an incomplete frame" : "ACP agent output ended")));
    child.stdout.on("close", () => this.#stop(new Error("ACP agent output closed")));
    child.stderr.on("data", (chunk: Buffer) => { this.#stderr = Math.min(STDERR_SATURATION, this.#stderr + chunk.length); });
    for (const pipe of [child.stdin, child.stdout, child.stderr]) {
      pipe.on("error", () => this.#stop(new Error("ACP agent pipe failure")));
    }
    child.stdin.on("close", () => this.#stop(new Error("ACP agent input closed")));
  }

  /** Coarse local diagnostic only: no bytes, exact lengths, or agent error strings. */
  get stderrActivity(): "none" | "present" | "saturated" {
    return this.#stderr === 0 ? "none" : this.#stderr < STDERR_SATURATION ? "present" : "saturated";
  }

  /** deadlineMs is an optional elapsed timeout; prompt requests need no whole-turn timer. */
  async request(method: string, params?: unknown, deadlineMs?: number, onWritten?: () => void): Promise<unknown> {
    if (this.#closed) throw this.#closed;
    if (this.#pending.size >= REQUEST_LIMIT) throw new Error("ACP in-flight request limit exceeded");
    if (deadlineMs !== undefined && deadlineMs !== Infinity &&
        (!Number.isFinite(deadlineMs) || deadlineMs <= 0 || deadlineMs > 2_147_483_647)) {
      throw new Error("Invalid ACP request deadline");
    }
    const id = this.#nextId++;
    if (!Number.isSafeInteger(id)) throw new Error("ACP request identifiers exhausted");
    const frame = encode({ jsonrpc: "2.0", id, method, params });
    if (this.#closed) throw this.#closed;
    // Local params can have a reentrant toJSON(). Recheck admission after encoding.
    if (this.#pending.size >= REQUEST_LIMIT) throw new Error("ACP in-flight request limit exceeded");
    const pending = Promise.withResolvers<unknown>();
    let sent = false;
    const timer = deadlineMs === undefined || deadlineMs === Infinity ? undefined : setTimeout(() => {
      const error = new Error("ACP request deadline exceeded");
      if (!this.#pending.delete(id)) return;
      pending.reject(error);
      // Do not let a timed-out request leave the queue and reach the agent later.
      if (!sent) this.#stop(error);
    }, deadlineMs);
    this.#pending.set(id, { resolve: pending.resolve, reject: pending.reject, timer });
    void this.#enqueue(frame).then(() => {
      sent = true;
      if (!this.#closed) onWritten?.();
    }, () => { /* stop already rejected the request */ }).catch(() => { this.#stop(new Error("ACP write acknowledgement failed")); });
    return pending.promise;
  }

  async notify(method: string, params?: unknown): Promise<void> {
    if (this.#closed) throw this.#closed;
    return this.#enqueue(encode({ jsonrpc: "2.0", method, params }));
  }

  close(): Promise<void> {
    return this.#stop(new Error("ACP transport closed"));
  }

  #enqueue(frame: Buffer): Promise<void> {
    if (this.#closed) return Promise.reject(this.#closed);
    if (this.#writes.length >= WRITE_LIMIT || this.#queuedBytes + frame.length > WRITE_BYTES) {
      const error = new Error("ACP outbound queue limit exceeded");
      this.#stop(error);
      return Promise.reject(error);
    }
    const { promise, resolve, reject } = Promise.withResolvers<void>();
    const timer = setTimeout(() => this.#stop(new Error("ACP agent input stalled")), WRITE_MS);
    this.#writes.push({ frame, resolve, reject, timer });
    this.#queuedBytes += frame.length;
    if (this.#writes.length === 1) this.#writeNext();
    return promise;
  }

  #writeNext(): void {
    const entry = this.#writes[0];
    if (!entry || this.#closed || !this.#spawned) return;
    // Exactly one outstanding stream write. Do not push the next frame into the
    // Node stream's internal buffer until the callback confirms this one drained.
    try {
      this.#child.stdin.write(entry.frame, error => {
        if (this.#closed) return;
        if (error) { this.#stop(new Error("ACP agent write failed")); return; }
        this.#writes.shift();
        this.#queuedBytes -= entry.frame.length;
        clearTimeout(entry.timer);
        entry.resolve();
        this.#writeNext();
      });
    } catch { this.#stop(new Error("ACP agent write failed")); }
  }

  #receive(chunk: Buffer): void {
    if (!this.#spawned || (isBun && !this.#anchor)) {
      this.#stop(new Error("ACP agent output received before process ownership was established"));
      return;
    }
    for (let offset = 0; offset < chunk.length && !this.#closed;) {
      const newline = chunk.indexOf(10, offset);
      const end = newline < 0 ? chunk.length : newline;
      const size = end - offset;
      if (this.#received + size > FRAME_BYTES) {
        this.#stop(new Error("ACP inbound frame limit exceeded"));
        return;
      }
      chunk.copy(this.#frame, this.#received, offset, end);
      this.#received += size;
      if (newline < 0) return;
      let message: unknown;
      try { message = JSON.parse(utf8.decode(this.#frame.subarray(0, this.#received))); }
      catch { this.#stop(new Error("Invalid ACP JSON frame")); return; }
      this.#received = 0;
      offset = end + 1;
      this.#dispatch(message);
    }
  }

  #dispatch(message: unknown): void {
    const invalid = () => this.#stop(new Error("Invalid ACP JSON-RPC message"));
    if (!object(message) || message.jsonrpc !== "2.0") { invalid(); return; }
    const id = message.id;
    const result = Object.hasOwn(message, "result");
    const error = Object.hasOwn(message, "error");
    if (Object.hasOwn(message, "method")) {
      if (typeof message.method !== "string" || result || error) { invalid(); return; }
      if (!Object.hasOwn(message, "id")) { this.#notification(message.method, message.params); return; }
      if (!validId(id) || this.#inboundIds.has(id)) { invalid(); return; }
      this.#peerRequest(id, message.method, message.params);
      return;
    }
    if (!validId(id) || result === error || Object.hasOwn(message, "params") ||
        (error && (!object(message.error) || !Number.isSafeInteger(message.error.code) ||
          typeof message.error.message !== "string"))) { invalid(); return; }
    // A valid but no-longer-pending reply (e.g. after a deadline) is not routed elsewhere.
    if (typeof id !== "number") return;
    const pending = this.#pending.get(id);
    if (!pending) return;
    this.#pending.delete(id);
    clearTimeout(pending.timer);
    if (error) pending.reject(new AcpRequestError());
    else pending.resolve(message.result);
  }

  #notification(method: string, params: unknown): void {
    if (this.#notifications + this.#inboundIds.size >= CALLBACK_LIMIT) {
      this.#stop(new Error("ACP inbound callback limit exceeded"));
      return;
    }
    // Invoke synchronously in wire order, but never await asynchronous work before
    // reading the next frame: it may be a reply needed by this callback.
    this.#notifications++;
    try {
      const result = this.#callbacks.notification?.(method, params);
      if (result !== undefined) {
        void Promise.resolve(result).then(() => { this.#notifications--; }, () => {
          this.#notifications--;
          this.#stop(new Error("ACP notification handler failed"));
        });
        return;
      }
      this.#notifications--;
    } catch {
      this.#notifications--;
      this.#stop(new Error("ACP notification handler failed"));
    }
  }

  #peerRequest(id: Id, method: string, params: unknown): void {
    if (this.#notifications + this.#inboundIds.size >= CALLBACK_LIMIT) {
      this.#stop(new Error("ACP inbound callback limit exceeded"));
      return;
    }
    this.#inboundIds.add(id);
    void this.#respond(id, method, params);
  }

  async #respond(id: Id, method: string, params: unknown): Promise<void> {
    try {
      let payload: JsonObject;
      try {
        if (!this.#callbacks.request) throw new AcpResponseError(-32601);
        payload = { result: (await this.#callbacks.request(method, params, id)) ?? null };
      } catch (error) {
        const code = error instanceof AcpResponseError ? error.code : undefined;
        payload = { error: code === -32601 ? { code, message: "Method not found" }
          : code === -32602 ? { code, message: "Invalid params" }
            : { code: -32603, message: "Internal error" } };
      }
      if (!this.#closed) await this.#enqueue(encode({ jsonrpc: "2.0", id, ...payload }));
    } catch { this.#stop(new Error("ACP client response failed")); }
    finally { this.#inboundIds.delete(id); }
  }

  #stop(reason: Error): Promise<void> {
    if (this.#cleanup) return this.#cleanup;
    this.#closed = reason;
    for (const pending of this.#pending.values()) {
      clearTimeout(pending.timer);
      pending.reject(reason);
    }
    this.#pending.clear();
    this.#inboundIds.clear();
    for (const write of this.#writes) {
      clearTimeout(write.timer);
      write.reject(reason);
    }
    this.#writes = [];
    this.#queuedBytes = 0;
    this.#frame = Buffer.alloc(0);
    this.#cleanup = Promise.resolve().then(() => this.#reap());
    // A failure-triggered stop may run before the owner calls close(). Preserve
    // the rejection in the shared promise without an unhandled rejection.
    void this.#cleanup.catch(() => {});
    void Promise.resolve().then(() => this.#callbacks.onClose?.(reason)).catch(() => {});
    return this.#cleanup;
  }

  #leaderExited(): boolean {
    return this.#exited || this.#child.exitCode !== null || this.#child.signalCode !== null;
  }

  async #reap(): Promise<void> {
    const pid = this.#child.pid;
    const deadline = performance.now() + REAP_MS;
    // Wait for spawn confirmation if close() ran immediately after start(). No
    // destructive signal is issued until the detached group is known to exist.
    while (pid !== undefined && !this.#spawned && !this.#leaderExited() && performance.now() < deadline) {
      await delay(10);
    }
    if (this.#anchor) {
      // The Linux pidfd names the original process group including after the
      // leader is reaped; it can never retarget to a reused numeric PID.
      try { this.#anchor.force(); } catch { /* only verified absence counts below */ }
      try { this.#anchor.close(); } catch { /* never delay pipe cleanup */ }
      this.#anchor = undefined;
    } else if (!isBun && pid !== undefined && pid > 1 && this.#spawned && !this.#leaderExited()) {
      // On Node/libuv the direct child cannot be reaped by the event loop in
      // between this check and the synchronous signal. SIGKILL while anchored;
      // don't TERM then escalate after the group leader may already be reaped.
      try { process.kill(-pid, "SIGKILL"); } catch { /* only verified absence counts below */ }
    }
    this.#child.stdin.destroy();
    this.#child.stdout.destroy();
    this.#child.stderr.destroy();
    if (pid === undefined) return; // Nothing was spawned.
    if (pid > 1) {
      do {
        if (this.#leaderExited()) {
          // Once reaped, a numeric PGID may refer to an unrelated process.
          // A non-destructive query is OK; no more destructive signals.
          try { process.kill(-pid, 0); }
          catch (error) { if (absent(error)) return; }
        }
        if (performance.now() >= deadline) break;
        await delay(10);
      } while (true);
    }
    // Shutdown must not keep this host alive indefinitely on an unproved reap.
    this.#child.unref();
    throw new Error("ACP owned process group shutdown could not be verified");
  }
}
