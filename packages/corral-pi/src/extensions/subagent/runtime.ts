// Host-owned search admission and accounting. Record every invocation before billable work.
import { randomUUID } from "node:crypto";
import { AuxiliaryHistory } from "./inspection.ts";

export type AuxiliaryKind = "web_search";
export type Outcome = "completed" | "uncertain" | "not_started";
export interface Invocation {
  readonly request: string;
  readonly kind: AuxiliaryKind;
  readonly provider: string;
  readonly model: string;
  readonly prompt: string;
  readonly sessionFile: string;
  readonly sessionId: string;
}
export interface AuxiliaryResult {
  readonly text: string;
  readonly outcome: "completed" | "uncertain";
}
interface AuxiliaryResponse extends AuxiliaryResult {
  readonly request: string;
}
export interface AuxiliaryOptions {
  readonly timeoutSecs: number;
  sessionId(): string;
  /** Search follows the current approved route, including an owner model switch. */
  searchModel(): { provider: string; model: string } | undefined;
  record(payload: Record<string, unknown>): Promise<Record<string, unknown>>;
  execute(invocation: Invocation, signal: AbortSignal): Promise<AuxiliaryResult>;
  changed?(): void;
}

// A single abortable FIFO slot. A queued cancellation never launches a model request.
class Slot {
  private active = false;
  private readonly queue: (() => void)[] = [];
  async take(signal: AbortSignal): Promise<() => void> {
    signal.throwIfAborted();
    if (!this.active) this.active = true;
    else await new Promise<void>((resolve, reject) => {
      const abort = () => {
        const index = this.queue.indexOf(wake);
        if (index >= 0) this.queue.splice(index, 1);
        reject(signal.reason);
      };
      const wake = () => { signal.removeEventListener("abort", abort); resolve(); };
      this.queue.push(wake);
      signal.addEventListener("abort", abort, { once: true });
    });
    return () => {
      const next = this.queue.shift();
      if (next) next(); else this.active = false;
    };
  }
  state() { return { running: this.active ? 1 : 0, queued: this.queue.length }; }
}

export interface AuxiliaryObservation {
  readonly request: string; readonly parent: string; readonly kind: AuxiliaryKind;
  readonly model: string; state: string;
}
export class AuxiliaryRuntime {
  private readonly observations = new Map<string, AuxiliaryObservation>();
  inspection(): readonly AuxiliaryObservation[] { return [...this.observations.values()].slice(-100).map(item => ({ ...item })); }
  private readonly history: AuxiliaryHistory;
  inspections() { return this.history.snapshot(); }
  private readonly slot = new Slot();
  private readonly controllers = new Set<AbortController>();
  private readonly requests = new Map<string, Promise<AuxiliaryResponse>>();
  private stopped = false;
  constructor(private readonly options: AuxiliaryOptions) {
    this.history = new AuxiliaryHistory(options.changed);
  }
  run(kind: AuxiliaryKind, id: string, prompt: string, signal?: AbortSignal): Promise<AuxiliaryResponse> {
    if (kind !== "web_search") return Promise.reject(new Error("Unknown auxiliary kind"));
    const previous = this.requests.get(id);
    if (previous) return previous;
    // Retries share this operation in memory; the transcript name must be fresh on relaunch.
    const request = randomUUID();
    const { promise, resolve, reject } = Promise.withResolvers<AuxiliaryResponse>();
    this.requests.set(id, promise);
    void this.perform(kind, request, prompt, signal).then(resolve, reject);
    return promise;
  }
  private async perform(kind: AuxiliaryKind, request: string, prompt: string, outer?: AbortSignal): Promise<AuxiliaryResponse> {
    const { options } = this;
    if (this.stopped) throw new Error("auxiliary session is closed");
    if (!prompt.trim() || prompt.length > 32768) throw new Error("auxiliary prompt must be 1-32768 characters");
    const binding = options.searchModel();
    if (!binding) throw new Error("web_search_unavailable: select an approved Codex or Claude subscription model");
    const { provider } = binding;
    const prefix = `${provider}/`;
    const model = binding.model.startsWith(prefix) ? binding.model.slice(prefix.length) : binding.model;
    this.history.begin(request, kind, `${provider}/${model}`, prompt);
    const controller = new AbortController();
    this.controllers.add(controller);
    const timeout = AbortSignal.timeout(options.timeoutSecs * 1000);
    const signal = AbortSignal.any([controller.signal, timeout, ...(outer ? [outer] : [])]);
    const observation: AuxiliaryObservation = { request, parent: options.sessionId(), kind, model: `${provider}/${model}`, state: "preparing" };
    this.observations.set(request, observation);
    const common = { kind: "auxiliary", request, usage_kind: kind };
    let release: (() => void) | undefined;
    let prepared = false;
    let started = false;
    let result: AuxiliaryResult | undefined;
    try {
      signal.throwIfAborted();
      const reference = await options.record({ ...common, action: "prepare", model: `${provider}/${model}` });
      prepared = true;
      if (typeof reference.session_file !== "string" || reference.session_id !== request) throw new Error("invalid auxiliary reference");
      observation.state = "queued";
      this.history.phase(request, "queued");
      release = await this.slot.take(signal);
      signal.throwIfAborted();
      await options.record({ ...common, action: "started" });
      started = true;
      observation.state = "running";
      this.history.phase(request, "running");
      signal.throwIfAborted();
      result = await options.execute({ request, kind, provider, model, prompt, sessionFile: reference.session_file, sessionId: request }, signal);
      return { ...result, request };
    } catch (error) {
      this.history.error(request, error);
      throw error;
    } finally {
      // Release only after the terminal record, without claiming success if recording fails.
      const outcome: Outcome = started ? result?.outcome ?? "uncertain" : "not_started";
      let recorded = false;
      try {
        if (prepared) await options.record({ ...common, action: "finish", outcome });
        recorded = true;
      } catch (error) {
        this.history.error(request, error); throw error;
      } finally {
        const settled = started && !recorded ? "uncertain" : outcome;
        observation.state = settled;
        try { this.history.finish(request, settled, result?.text); }
        finally { release?.(); this.controllers.delete(controller); }
      }
    }
  }
  /** Close is permanent. Ordinary turn cancellation uses each tool's operation signal. */
  async close(): Promise<void> {
    this.stopped = true;
    try { await this.cancelAll(); }
    finally { this.history.dispose(); }
  }
  async cancelAll(): Promise<void> {
    for (const controller of this.controllers) controller.abort(new Error("parent cancelled or reloaded"));
    await Promise.allSettled(this.requests.values());
  }
  state() { return { web_search: this.slot.state(), stopped: this.stopped }; }
}
