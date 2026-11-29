import { stripVTControlCharacters } from "node:util";
import { AcpExecutableError, AcpRequestError, AcpResponseError, AcpTransport, type AcpTransportCallbacks, type AcpTransportStartOptions } from "./transport.ts";

import {
  actorId, byCategory, choices, completeConfig, keys, legacy, MAX_SETTINGS_BYTES, obj, offered, recordableId, wireId, withdrawn,
  type AcpOptionReceipt, type AcpSessionSettings, type AcpStartupOptions, type Choice, type Key, type LegacyKey, type Obj,
} from "./options.ts";

type AcpSpawnOptions = Pick<AcpTransportStartOptions, "command" | "args" | "cwd" | "binding" | "env">;
export interface AcpSessionStartOptions extends AcpSpawnOptions {
  mode?: string;
  model?: string;
  effort?: string;
}

export type AcpSessionTransport = Pick<AcpTransport, "request" | "notify" | "close"> &
  Partial<Pick<AcpTransport, "agentIdentity">>;

export interface AcpNegotiatedSession {
  readonly agent_session_id: string;
  readonly load_session: boolean;
  readonly options: Readonly<{ mode?: string; model?: string; effort?: string }>;
  readonly settings: AcpSessionSettings;
  readonly agent?: Readonly<NonNullable<AcpTransport["agentIdentity"]>>;
}
export type AcpSessionConnect = (
  options: AcpSpawnOptions,
  callbacks: AcpTransportCallbacks,
) => AcpSessionTransport;

export type AcpSessionState = "new" | "starting" | "idle" | "configuring" | "prompting" | "cancelling" | "lost" | "stopped";
const stops = ["end_turn", "max_tokens", "max_turn_requests", "refusal"] as const;
const toolKinds = ["read", "edit", "delete", "move", "search", "execute", "think", "fetch", "switch_mode", "other"] as const;
const toolStatuses = ["pending", "in_progress", "completed", "failed"] as const;
const permissionKinds = ["allow_once", "allow_always", "reject_once", "reject_always"] as const;

/** A protocol turn, never a Corral task outcome. */
export type AcpPromptResult =
  | { kind: "completed"; stopReason: (typeof stops)[number] }
  | { kind: "interrupted"; reason: "cancelled" | "cancel_unconfirmed" | "session_stopped" }
  | { kind: "lost"; reason: "transport_lost" | "prompt_failed" | "invalid_response" };

export type AcpSessionUpdate =
  | { kind: "text"; text: string }
  | { kind: "tool"; toolCallId: string; toolKind?: (typeof toolKinds)[number]; status?: (typeof toolStatuses)[number] };

export type AcpPermissionOutcome = { outcome: "selected"; optionId: string } | { outcome: "cancelled" };

export interface AcpPermissionRequest {
  readonly requestId: string | number;
  readonly toolCall: Readonly<Obj>;
  readonly grantSafe: boolean;
  readonly sessionId: string;
  readonly toolCallId: string;
  readonly options: ReadonlyArray<Readonly<{ optionId: string; kind: (typeof permissionKinds)[number] }>>;
}

export interface AcpSessionHooks {
  onUpdate?(update: AcpSessionUpdate): void;
  onTextLimit?(): void;
  onLoss?(): void;
  onOptionChanged?(receipt: AcpOptionReceipt, snapshot: AcpNegotiatedSession): void;
  onSettingsChanged?(snapshot: AcpNegotiatedSession): void;
  /** The host owns authenticated owner decisions and receipts for this exact request. */
  holdPermission?(request: AcpPermissionRequest, signal: AbortSignal): AcpPermissionOutcome | Promise<AcpPermissionOutcome>;
}

const diagnostics = {
  already_started: "already started", option_busy: "not idle", startup_timeout: "startup deadline exceeded",
  executable_unavailable: "agent executable not found or not executable",
  startup_failed: "startup failed", session_stopped: "session stopped", protocol_version: "protocol v1 required",
  invalid_session_identity: "invalid session identity", option_not_advertised: "requested option not advertised",
  option_unverified: "requested option not verified", transport_lost: "transport lost", option_timeout: "option deadline exceeded",
  agent_rejected: "agent rejected request; check its configuration or authentication",
  option_stale: "option value changed; refresh settings", option_audit_failed: "could not save settings receipt",
  option_invalid: "invalid option request",
  mode_withdrawn: "requested mode not offered once the other options were set",
  model_withdrawn: "requested model not offered once the other options were set",
  effort_withdrawn: "requested effort not offered once the other options were set",
} as const;
const withdrawnReason = { mode: "mode_withdrawn", model: "model_withdrawn", effort: "effort_withdrawn" } as const;
export class AcpSessionError extends Error {
  constructor(readonly reason: keyof typeof diagnostics) { super(`ACP ${diagnostics[reason]}`); }
}

const STARTUP_MS = 30_000;
const OPTION_MS = 30_000;
const CANCEL_CONFIRM_MS = 5_000;
const TURN_TEXT_MAX = 16_384;
const cancelPermission = () => ({ outcome: { outcome: "cancelled" } });
const safeId = (value: unknown): value is string => wireId(value) && /^[a-zA-Z0-9_.:/@+-]{1,256}$/.test(value);
const known = <T extends string>(value: unknown, values: readonly T[]): value is T => values.some(v => v === value);

function sameCurrents(a: readonly Choice[], b: readonly Choice[]): boolean {
  return a.length === b.length && a.every(({ option, legacyKey }) => b.some(other =>
    other.option.id === option.id && other.option.category === option.category &&
    other.option.current_value === option.current_value && other.legacyKey === legacyKey));
}

type Rpc = (method: string, params: Obj) => Promise<Obj>;

interface Turn {
  abort: AbortController;
  textLeft: number;
  textOmitted?: boolean;
  cancelTimer?: ReturnType<typeof setTimeout>;
  resolve(result: AcpPromptResult): void;
}

export class AcpSession {
  #state: AcpSessionState = "new";
  #transport?: AcpSessionTransport;
  #closing?: Promise<void>;
  #startup?: AbortController;
  #change?: AbortController;
  #opened: Obj = {};
  #requested: AcpStartupOptions = Object.freeze({});
  #sessionId?: string;
  #negotiated?: AcpNegotiatedSession;
  #turn?: Turn;
  #config: unknown;
  #configRevision = 0;
  #legacyCurrent: Partial<Record<LegacyKey, string>> = {};
  #legacyChanged?: () => void;
  readonly #connect: AcpSessionConnect;
  readonly #hooks: AcpSessionHooks;

  constructor(hooks: AcpSessionHooks = {}, connect: AcpSessionConnect = AcpTransport.start) {
    this.#hooks = hooks;
    this.#connect = connect;
  }

  get state(): AcpSessionState { return this.#state; }
  /** Startup facts, not evidence of authentication or permission to resume. */
  get negotiated(): AcpNegotiatedSession | undefined { return this.#negotiated; }
  get loadSessionAvailable(): boolean { return this.#negotiated?.load_session === true; }

  async start({ mode, model, effort, ...launch }: AcpSessionStartOptions): Promise<void> {
    const options = { mode, model, effort };
    if (this.#state !== "new") throw new AcpSessionError("already_started");
    const requested: AcpStartupOptions = Object.freeze(Object.fromEntries(keys.flatMap(key =>
      options[key] === undefined ? [] : [[key, options[key]]])));
    if (Object.values(requested).some(value => !recordableId(value)) ||
        Buffer.byteLength(JSON.stringify({ requested, options: [] })) > MAX_SETTINGS_BYTES) {
      throw new AcpSessionError("option_not_advertised");
    }
    this.#requested = requested;
    this.#state = "starting";
    const deadline = performance.now() + STARTUP_MS;
    const startup = this.#startup = new AbortController();
    const timeout = () => new AcpSessionError("startup_timeout");
    const timer = setTimeout(() => startup.abort(timeout()), STARTUP_MS);
    const aborted = new Promise<never>((_, reject) => {
      startup.signal.addEventListener("abort", () => reject(startup.signal.reason), { once: true });
    });
    const negotiate = async () => {
      const transport = this.#transport = this.#connect(launch, {
        request: (method, params, id) => this.#requestFromAgent(method, params, id),
        notification: (method, params) => this.#notification(method, params),
        onClose: reason => this.#lose({ kind: "lost", reason: "transport_lost" },
          reason instanceof AcpExecutableError ? new AcpSessionError("executable_unavailable") : undefined),
      });
      const rpc = async (method: string, params: Obj): Promise<Obj> => {
        startup.signal.throwIfAborted();
        const remaining = Math.ceil(deadline - performance.now());
        if (remaining <= 0) throw timeout();
        const result = obj(await transport.request(method, params, remaining));
        startup.signal.throwIfAborted();
        if (!result) throw new AcpSessionError("startup_failed");
        if (this.#sessionId !== undefined && "sessionId" in result && result.sessionId !== this.#sessionId) {
          throw new AcpSessionError("invalid_session_identity");
        }
        return result;
      };
      const init = await rpc("initialize", {
        protocolVersion: 1,
        clientCapabilities: { fs: { readTextFile: false, writeTextFile: false }, terminal: false },
      });
      if (init.protocolVersion !== 1) throw new AcpSessionError("protocol_version");
      const opened = await rpc("session/new", { cwd: launch.cwd, mcpServers: [] });
      if (!recordableId(opened.sessionId)) throw new AcpSessionError("invalid_session_identity");
      this.#sessionId = opened.sessionId;
      await this.#setOptions(opened, requested, rpc, startup.signal);
      const agent = transport.agentIdentity;
      return Object.freeze({
        agent_session_id: opened.sessionId,
        load_session: obj(init.agentCapabilities)?.loadSession === true,
        ...(agent ? { agent: Object.freeze({ ...agent }) } : {}),
      });
    };
    try {
      const negotiated = await Promise.race([aborted, negotiate()]);
      startup.signal.throwIfAborted();
      if (performance.now() >= deadline) throw timeout();
      const settings = this.#settings();
      if (keys.some(key => requested[key] !== undefined && settings.options[key] !== requested[key])) {
        throw new AcpSessionError("option_unverified");
      }
      this.#negotiated = Object.freeze({ ...negotiated, ...settings });
      this.#state = "idle";
    } catch (error) {
      const failure = error instanceof AcpSessionError ? error : new AcpSessionError(
        error instanceof AcpExecutableError ? "executable_unavailable" : error instanceof AcpRequestError ? "agent_rejected" : "startup_failed");
      startup.abort(failure);
      if (this.state === "starting") this.#lose({ kind: "lost", reason: "transport_lost" });
      // If loss was reported synchronously by the connection factory, it may
      // have happened before the transport itself was assigned.
      void this.#closeOwned().catch(() => {});
      throw failure;
    } finally {
      clearTimeout(timer);
      this.#startup = undefined;
    }
  }

  async #setOptions(opened: Obj, options: AcpStartupOptions, rpc: Rpc, signal: AbortSignal): Promise<void> {
    this.#opened = { modes: opened.modes, models: opened.models };
    this.#config = opened.configOptions;
    for (const key of ["mode", "model"] as const) {
      const definition = legacy[key];
      const current = obj(opened[definition.field])?.[definition.current];
      if (recordableId(current)) this.#legacyCurrent[key] = current;
    }
    const choice = (key: Key, value: string): Choice => {
      const current = byCategory(this.#config, this.#choices(), key);
      if (!offered(current, value)) throw new AcpSessionError("option_not_advertised");
      return current;
    };
    // Validate the entire explicit request before changing any provider setting.
    const targets = keys.flatMap(key => {
      const value = options[key];
      return value === undefined ? [] : [{ key, value, initial: choice(key, value) }];
    });
    const sameSelector = (key: Key, value: string, initial: Choice): Choice => {
      const list = this.#choices();
      const current = byCategory(this.#config, list, key);
      // An earlier change (a model, say) may drop this selector or this value from the catalog.
      if (withdrawn(list, key) || (current?.option.id === initial.option.id && !offered(current, value))) {
        throw new AcpSessionError(withdrawnReason[key]);
      }
      if (!offered(current, value) || current.option.id !== initial.option.id || current.legacyKey !== initial.legacyKey) {
        throw new AcpSessionError("option_unverified");
      }
      return current;
    };
    for (const { key, value, initial } of targets) {
      const current = sameSelector(key, value, initial);
      if (current.option.current_value !== value) await this.#applyOption(current, value, rpc, signal);
    }
    for (const { key, value, initial } of targets) {
      if (sameSelector(key, value, initial).option.current_value !== value) throw new AcpSessionError("option_unverified");
    }
  }

  /** The host must supply an authenticated actor and a synchronous durable receipt sink. */
  async setOption(configId: string, value: string, expectedValue: string, actor: string): Promise<AcpOptionReceipt> {
    const transport = this.#transport;
    const snapshot = this.#negotiated;
    if (this.#state === "lost") throw new AcpSessionError("transport_lost");
    if (this.#state === "stopped") throw new AcpSessionError("session_stopped");
    if (this.#state !== "idle" || !transport || !snapshot) throw new AcpSessionError("option_busy");
    if (!recordableId(configId) || !recordableId(value) || !recordableId(expectedValue) || !actorId(actor)) {
      throw new AcpSessionError("option_invalid");
    }
    const before = this.#choices();
    const choice = before.find(({ option }) => option.id === configId);
    if (!offered(choice, value)) throw new AcpSessionError("option_not_advertised");
    if (choice.option.current_value !== expectedValue) throw new AcpSessionError("option_stale");
    const audit = this.#hooks.onOptionChanged;
    if (!audit) throw new AcpSessionError("option_audit_failed");

    this.#state = "configuring";
    const change = this.#change = new AbortController();
    const { signal } = change;
    const deadline = performance.now() + OPTION_MS;
    const timeout = () => new AcpSessionError("option_timeout");
    const timer = setTimeout(() => change.abort(timeout()), OPTION_MS);
    const aborted = new Promise<never>((_, reject) => {
      signal.addEventListener("abort", () => reject(signal.reason), { once: true });
    });
    const rpc: Rpc = async (method, params) => {
      signal.throwIfAborted();
      const remaining = Math.ceil(deadline - performance.now());
      if (remaining <= 0) throw timeout();
      const result = obj(await transport.request(method, params, remaining));
      signal.throwIfAborted();
      if (!result || ("sessionId" in result && result.sessionId !== this.#sessionId)) {
        throw new AcpSessionError("option_unverified");
      }
      return result;
    };
    try {
      await Promise.race([aborted, value === expectedValue ? Promise.resolve() : this.#applyOption(choice, value, rpc, signal)]);
      signal.throwIfAborted();
      if (performance.now() >= deadline) throw timeout();
      const after = this.#choices();
      // A partial result or unexpected change to any previously offered selector
      // is not a verified owner edit. Do not allow more prompts in that case.
      for (const previous of before) {
        const observed = after.find(({ option }) => option.id === previous.option.id);
        // The agent may drop a selector the change made irrelevant; the changed one must remain.
        if (!observed && previous.option.id !== configId) continue;
        const expected = previous.option.id === configId ? value : previous.option.current_value;
        if (!observed || observed.option.current_value !== expected || observed.legacyKey !== previous.legacyKey ||
            observed.option.category !== previous.option.category) throw new AcpSessionError("option_unverified");
      }
      const negotiated = Object.freeze({ ...snapshot, ...this.#settings() });
      const receipt = Object.freeze({ config_id: configId, actor, old_value: expectedValue, new_value: value });
      try { audit(receipt, negotiated); } catch { throw new AcpSessionError("option_audit_failed"); }
      signal.throwIfAborted();
      this.#negotiated = negotiated;
      this.#state = "idle";
      return receipt;
    } catch (error) {
      const failure = error instanceof AcpSessionError ? error : error instanceof AcpRequestError
        ? new AcpSessionError("agent_rejected") : new AcpSessionError("option_unverified");
      change.abort(failure);
      this.#lose({ kind: "lost", reason: "transport_lost" });
      throw failure;
    } finally {
      clearTimeout(timer);
      this.#change = undefined;
    }
  }

  async #applyOption(choice: Choice, value: string, rpc: Rpc, signal: AbortSignal): Promise<void> {
    const { option, legacyKey } = choice;
    const sessionId = this.#sessionId;
    if (legacyKey) {
      const definition = legacy[legacyKey];
      await rpc(`session/set_${legacyKey}`, { sessionId, [definition.arg]: value });
      // Legacy setters acknowledge with an empty result. A same-session
      // current update must independently verify the accepted value.
      await this.#waitForLegacy(legacyKey, value, signal);
    } else {
      const revision = this.#configRevision;
      const known = this.#choices();
      const result = await rpc("session/set_config_option", { sessionId, configId: option.id, value });
      signal.throwIfAborted();
      const catalog = choices(result.configOptions, this.#opened, this.#legacyCurrent, this.#requested);
      const acknowledged = catalog.find(({ option: item, legacyKey }) => !legacyKey && item.id === option.id);
      if (!completeConfig(result.configOptions) || !acknowledged || acknowledged.option.category !== option.category ||
          acknowledged.option.current_value !== value) throw new AcpSessionError("option_unverified");
      // A same-session full-state notification observed while awaiting the RPC
      // must agree with the response, not be overwritten by older evidence. One that only
      // restates the state before this request (agy's late echo of the previous change)
      // carries no news, and the response wins.
      if (revision === this.#configRevision || sameCurrents(known, this.#choices())) this.#config = result.configOptions;
      else if (!completeConfig(this.#config) || !sameCurrents(catalog, this.#choices())) {
        throw new AcpSessionError("option_unverified");
      }
    }
    const current = this.#choices().find(({ option: item, legacyKey: source }) => item.id === option.id && source === legacyKey);
    if (current?.option.current_value !== value || current.option.category !== option.category) {
      throw new AcpSessionError("option_unverified");
    }
  }

  #choices(): readonly Choice[] { return choices(this.#config, this.#opened, this.#legacyCurrent, this.#requested); }

  #settings(): Pick<AcpNegotiatedSession, "options" | "settings"> {
    const list = this.#choices();
    const options: Partial<Record<Key, string>> = {};
    for (const key of keys) {
      const choice = byCategory(this.#config, list, key);
      if (choice) options[key] = choice.option.current_value;
    }
    return {
      options: Object.freeze(options),
      settings: Object.freeze({ requested: this.#requested, options: Object.freeze(list.map(({ option }) => option)) }),
    };
  }

  #refreshSettings(): void {
    const snapshot = this.#negotiated;
    if (!snapshot || this.#state === "configuring") return;
    const next = Object.freeze({ ...snapshot, ...this.#settings() });
    if (JSON.stringify(next.settings) === JSON.stringify(snapshot.settings)) return;
    try { this.#hooks.onSettingsChanged?.(next); }
    catch { this.#lose({ kind: "lost", reason: "transport_lost" }); return; }
    this.#negotiated = next;
  }

  #waitForLegacy(key: LegacyKey, value: string, signal: AbortSignal): Promise<void> {
    if (this.#legacyCurrent[key] === value) return Promise.resolve();
    return new Promise<void>((resolve, reject) => {
      const cleanup = () => { this.#legacyChanged = undefined; signal.removeEventListener("abort", abort); };
      const abort = () => { cleanup(); reject(signal.reason); };
      if (signal.aborted) { abort(); return; }
      signal.addEventListener("abort", abort, { once: true });
      this.#legacyChanged = () => {
        if (this.#legacyCurrent[key] === value) { cleanup(); resolve(); }
      };
    });
  }

  async prompt(text: string, onWritten?: () => void): Promise<AcpPromptResult> {
    const transport = this.#transport;
    if (this.#state !== "idle" || !transport || this.#sessionId === undefined) throw new AcpSessionError("option_busy");
    const { promise, resolve } = Promise.withResolvers<AcpPromptResult>();
    const turn = this.#turn = { resolve, abort: new AbortController(), textLeft: TURN_TEXT_MAX };
    this.#state = "prompting";
    void (async () => {
      try {
        const result = obj(await transport.request("session/prompt", {
          sessionId: this.#sessionId, prompt: [{ type: "text", text }],
        }, Infinity, onWritten));
        if (this.#turn !== turn) return;
        const stopReason = result?.stopReason;
        if (!result || ("sessionId" in result && result.sessionId !== this.#sessionId) ||
            (stopReason !== "cancelled" && !known(stopReason, stops))) {
          this.#lose({ kind: "lost", reason: "invalid_response" });
        } else if (stopReason === "cancelled") {
          this.#state = "idle";
          this.#settle({ kind: "interrupted", reason: "cancelled" });
        } else if (this.#state === "cancelling") {
          this.#lose({ kind: "interrupted", reason: "cancel_unconfirmed" });
        } else {
          this.#state = "idle";
          this.#settle({ kind: "completed", stopReason });
        }
      } catch {
        if (this.#turn === turn) this.#lose({ kind: "lost", reason: "prompt_failed" });
      }
    })();
    return promise;
  }

  async cancel(): Promise<boolean> {
    const turn = this.#turn;
    if (!turn || this.#state !== "prompting" || !this.#transport) return false;
    this.#state = "cancelling";
    turn.cancelTimer = setTimeout(() => {
      if (this.#turn === turn) this.#lose({ kind: "interrupted", reason: "cancel_unconfirmed" });
    }, CANCEL_CONFIRM_MS);
    turn.cancelTimer.unref();
    try {
      // Queue cancel before releasing any held permissions.
      const sent = this.#transport.notify("session/cancel", { sessionId: this.#sessionId });
      turn.abort.abort("cancelled");
      await sent;
      return true;
    } catch {
      if (this.#turn === turn) this.#lose({ kind: "lost", reason: "transport_lost" });
      return false;
    }
  }

  stop(): Promise<void> {
    this.#state = "stopped";
    this.#startup?.abort(new AcpSessionError("session_stopped"));
    this.#change?.abort(new AcpSessionError("session_stopped"));
    this.#settle({ kind: "interrupted", reason: "session_stopped" });
    return this.#closeOwned();
  }

  #closeOwned(): Promise<void> {
    const transport = this.#transport;
    if (!transport) return Promise.resolve();
    return this.#closing ??= Promise.resolve().then(() => transport.close());
  }

  #settle(result: AcpPromptResult): void {
    const turn = this.#turn;
    this.#turn = undefined;
    clearTimeout(turn?.cancelTimer);
    turn?.abort.abort(this.#state === "stopped" ? "session_stopped" :
      this.#state === "lost" ? "transport_lost" :
      result.kind === "interrupted" && result.reason === "cancelled" ? "cancelled" : "turn_ended");
    turn?.resolve(result);
  }

  #lose(result: AcpPromptResult, startupError?: AcpSessionError): void {
    if (this.#state === "lost" || this.#state === "stopped") return;
    this.#state = "lost";
    this.#startup?.abort(startupError ?? new AcpSessionError("transport_lost"));
    this.#change?.abort(new AcpSessionError("transport_lost"));
    this.#settle(result);
    void this.#closeOwned().catch(() => {});
    try { this.#hooks.onLoss?.(); } catch { /* Local observation only. */ }
  }

  async #requestFromAgent(method: string, params: unknown, requestId: string | number): Promise<unknown> {
    if (method !== "session/request_permission") throw new AcpResponseError(-32601);
    const request = obj(params);
    const turn = this.#turn;
    if (!request || request.sessionId !== this.#sessionId || !this.#sessionId ||
        this.#state !== "prompting" || !turn || (!safeId(requestId) && !Number.isSafeInteger(requestId))) return cancelPermission();
    const occurrences = new Map<string, number>();
    const offered = Array.isArray(request.options) ? request.options.map(obj) : [];
    for (const option of offered) {
      if (wireId(option?.optionId)) occurrences.set(option.optionId, (occurrences.get(option.optionId) ?? 0) + 1);
    }
    const options = offered.flatMap(option => {
      const { optionId, kind } = option ?? {};
      return safeId(optionId) && known(kind, permissionKinds) ? [Object.freeze({ optionId, kind })] : [];
    });
    const allow = options.find(option => option.kind === "allow_once");
    const grantSafe = !!allow && offered.filter(option => option?.kind === "allow_once").length === 1 &&
      occurrences.get(allow.optionId) === 1;
    const toolCall = obj(request.toolCall) ?? {};
    const toolCallId = safeId(toolCall.toolCallId) ? toolCall.toolCallId : "";
    const hold = this.#hooks.holdPermission;
    if (hold && safeId(this.#sessionId)) {
      const exact = Object.freeze({ requestId, sessionId: this.#sessionId, toolCallId, toolCall: Object.freeze(toolCall),
        options: Object.freeze(options), grantSafe: grantSafe && !!toolCallId });
      const signal = turn.abort.signal;
      const decision = await new Promise<AcpPermissionOutcome | undefined>(resolve => {
        const finish = (outcome?: AcpPermissionOutcome) => { signal.removeEventListener("abort", abort); resolve(outcome); };
        const abort = () => finish();
        if (signal.aborted) { abort(); return; }
        signal.addEventListener("abort", abort, { once: true });
        try { void Promise.resolve(hold(exact, signal)).then(finish, abort); } catch { abort(); }
      });
      if (this.#turn !== turn || this.#state !== "prompting" || signal.aborted) return cancelPermission();
      if (decision?.outcome === "cancelled") return cancelPermission();
      if (decision?.outcome === "selected" && occurrences.get(decision.optionId) === 1 && options.some(option =>
        option.optionId === decision.optionId && (option.kind === "reject_once" || (option.kind === "allow_once" && exact.grantSafe)))) {
        return { outcome: { outcome: "selected", optionId: decision.optionId } };
      }
    }
    const deny = options.find(option => option.kind === "reject_once" && occurrences.get(option.optionId) === 1);
    return deny ? { outcome: { outcome: "selected", optionId: deny.optionId } } : cancelPermission();
  }

  #notification(method: string, params: unknown): void {
    if (method !== "session/update" || !this.#sessionId) return;
    const notification = obj(params);
    if (notification?.sessionId !== this.#sessionId) return;
    const update = obj(notification.update);
    if (!update) return;
    if (this.#state === "lost" || this.#state === "stopped") return;
    switch (update.sessionUpdate) {
      case "config_option_update":
        this.#config = update.configOptions;
        this.#configRevision++;
        this.#refreshSettings();
        return;
      case "current_mode_update":
      case "current_model_update": {
        const key = update.sessionUpdate === "current_mode_update" ? "mode" : "model";
        const value = update[legacy[key].current];
        this.#legacyCurrent[key] = recordableId(value) ? value : undefined;
        this.#legacyChanged?.();
        this.#refreshSettings();
        return;
      }
    }
    const turn = this.#turn;
    if (!turn || (this.#state !== "prompting" && this.#state !== "cancelling") || !this.#hooks.onUpdate) return;
    let projected: AcpSessionUpdate;
    if (update.sessionUpdate === "agent_message_chunk") {
      const content = obj(update.content);
      if (content?.type !== "text" || typeof content.text !== "string" || turn.textOmitted) return;
      const normalized = stripVTControlCharacters(content.text)
        .replace(/[\x00-\x08\x0b-\x1f\x7f-\x9f\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/g, "").toWellFormed();
      const text = normalized.slice(0, turn.textLeft).replace(/[\uD800-\uDBFF]$/, "");
      turn.textLeft -= text.length;
      if (text) {
        try { this.#hooks.onUpdate({ kind: "text", text }); } catch { /* Local observation only. */ }
      }
      if (normalized.length > text.length) {
        turn.textOmitted = true;
        try { this.#hooks.onTextLimit?.(); } catch { /* Local observation only. */ }
      }
      return;
    } else if ((update.sessionUpdate === "tool_call" || update.sessionUpdate === "tool_call_update") && safeId(update.toolCallId)) {
      projected = { kind: "tool", toolCallId: update.toolCallId };
      if (known(update.kind, toolKinds)) projected.toolKind = update.kind;
      if (known(update.status, toolStatuses)) projected.status = update.status;
    } else return;
    try { this.#hooks.onUpdate(projected); } catch { /* Local observation only. */ }
  }
}
