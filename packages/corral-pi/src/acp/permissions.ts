import { createHash, randomUUID } from "node:crypto";
import { isAbsolute } from "node:path";
import { BridgeRefusal } from "../bridge/protocol.ts";
import type { CardQuestion } from "../host/remote/cards.ts";
import type { RemoteRegistry } from "../host/remote/registry.ts";
import { parseCursor, type CardBrief } from "../host/remote/state.ts";
import { ACP_QUESTION_PREFIX, parseAcpQuestionAnswer, type AcpQuestions } from "./questions.ts";
import type { AcpPermissionRequest } from "./session.ts";

export const ACP_PERMISSION_TIMEOUT_MS = 120_000;
const MAX_HELD = 4;
const MAX_REQUESTS_PER_TURN = 128;
const MAX_RECEIPTS = 8;
const DETAIL_BYTES = 8 * 1024; // Four full details fit in one bridge part (48 KiB).
const TITLE = "ACP permission request";

type Reason = "owner" | "unattended" | "details_unavailable" | "request_limit" | "duplicate_request" |
  "timeout" | "cancelled" | "shutdown" | "agent_lost" | "turn_ended";
export interface AcpPermissionReceipt {
  readonly card_id: string;
  readonly turn: number;
  readonly timestamp: string;
  /** Owner's decision only; never proof of delivery, execution or task success. */
  readonly decision: "allow_once" | "denied" | "expired";
  readonly reason: Reason;
}

type ObjectValue = Record<string, unknown>;
const record = (value: unknown): ObjectValue | undefined =>
  typeof value === "object" && value !== null && !Array.isArray(value) ? value as ObjectValue : undefined;
const onlyKeys = (value: ObjectValue, allowed: readonly string[]) => Object.keys(value).every(k => allowed.includes(k));
const exactKeys = (value: ObjectValue, expected: readonly string[]) =>
  Object.keys(value).length === expected.length && expected.every(k => Object.hasOwn(value, k));
const cancelled = { outcome: "cancelled" } as const;
type Outcome = typeof cancelled | { outcome: "selected"; optionId: string };
type Scope = { sessionId: string; turn: number };
type Choice = "allow_once" | "deny";
interface Card extends CardBrief {
  kind: "permission";
  opened_at: string;
  body_more: boolean;
  permission: { harness: string; action?: string; command?: string; cwd?: string; paths?: string[] };
  questions: [CardQuestion];
}

// Never sanitize to a different grantable command/path. Reject invisible or
// ambiguous strings; live display fields are never persisted in a receipt.
function plain(value: unknown, max: number): string | undefined {
  if (typeof value !== "string" || !value.trim() || !value.isWellFormed() ||
      Buffer.byteLength(value) > max || /[\p{Cc}\p{Cf}\p{Zl}\p{Zp}\p{Default_Ignorable_Code_Point}]/u.test(value)) return;
  return value;
}
function absolute(value: unknown): string | undefined {
  const path = plain(value, 1024);
  return path && isAbsolute(path) ? path : undefined;
}
function paths(value: unknown, decode: (value: unknown) => string | undefined): string[] | undefined {
  if (!Array.isArray(value) || value.length < 1 || value.length > 8) return;
  const result = value.map(decode);
  if (result.every(path => path !== undefined)) return result;
}

/** The agy 1.5.19 Default terminal request repeats its arguments and command
 * title. Never treat its title or its tool summary as a substitute for arguments. */
function agyExecution(call: ObjectValue, toolCallId: string): { action: string; command: string } | undefined {
  if (!exactKeys(call, ["sessionUpdate", "toolCallId", "name", "args", "status", "kind", "title", "rawInput"]) ||
      call.sessionUpdate !== "tool_call" || call.name !== "run_command" || call.status !== "pending" ||
      call.kind !== "execute" || !plain(toolCallId, 256) || call.toolCallId !== toolCallId) return;
  const args = record(call.args);
  const raw = record(call.rawInput);
  const keys = ["CommandLine", "WaitMsBeforeAsync", "toolSummary"];
  if (!args || !raw || !exactKeys(args, keys) || !exactKeys(raw, keys)) return;
  const command = plain(raw.CommandLine, 2048);
  const summary = plain(raw.toolSummary, 512);
  if (!command || !summary || raw.WaitMsBeforeAsync !== 5000 || command !== call.title ||
      keys.some(key => args[key] !== raw[key])) return;
  return { command, action: `execute: ${call.name}; WaitMsBeforeAsync=${raw.WaitMsBeforeAsync}; toolSummary=${JSON.stringify(summary)}` };
}

function bounded(detail: Card["permission"], complete: boolean) {
  // Do not drop arguments or show partial targets just to fit a frame.
  if (Buffer.byteLength(JSON.stringify(detail)) > DETAIL_BYTES - 1024) {
    return { detail: { harness: detail.harness }, complete: false };
  }
  return { detail, complete };
}

/** Project the *held* toolCall, not an earlier update or task text. Unknown
 * action schemas are deny-only. A title is not a command, and session cwd is
 * not evidence of the proposed command's cwd. */
function describe(harnessName: string | undefined, request: AcpPermissionRequest) {
  const call = record(request.toolCall) ?? {};
  const harness = plain(harnessName, 256);
  const knownCall = onlyKeys(call, ["toolCallId", "title", "kind", "status", "rawInput", "locations", "content", "rawOutput"]);
  if (harness === "agy" && !knownCall) {
    // Do not project fragments of a conflicting native proposal as generic ACP fields.
    const execution = agyExecution(call, request.toolCallId);
    // agy omits cwd. Only this literal grammar names both program and sole operand
    // absolutely. Never shell-parse, normalize, or infer a directory to make a
    // proposal grantable. This offers a choice; it does not authorize the read.
    const path = execution && /^\/bin\/cat ((?:\/[A-Za-z0-9_.-]+)+)$/.exec(execution.command)?.[1];
    if (path && !path.split("/").some(component => component === "." || component === "..")) {
      return bounded({ harness, ...execution, paths: [path] }, true);
    }
    return bounded({ harness, ...execution }, false);
  }
  const title = plain(call.title, 512);
  const kind = plain(call.kind, 64);
  const raw = record(call.rawInput);
  const detail: Card["permission"] = { harness: harness ?? "Unknown ACP harness" };
  if (title) detail.action = kind ? `${kind}: ${title}` : title;
  const command = plain(raw?.command, 2048);
  if (command !== undefined) detail.command = command;
  const cwd = absolute(raw?.cwd);
  if (cwd !== undefined) detail.cwd = cwd;
  const locations = paths(call.locations, value => absolute(record(value)?.path));
  const inputPaths = raw?.path !== undefined ? paths([raw.path], absolute) : paths(raw?.paths, absolute);
  if (locations || inputPaths) detail.paths = locations ?? inputPaths;
  const pending = call.status === undefined || call.status === null || call.status === "pending";
  const noAdditionalContent = (call.content == null || Array.isArray(call.content) && call.content.length === 0) && call.rawOutput == null;
  const safeLocationShapes = Array.isArray(call.locations) && call.locations.every(value => {
    const location = record(value);
    return location && onlyKeys(location, ["path", "line"]) && location.line == null;
  });
  let complete = Boolean(harness && title && knownCall && pending && noAdditionalContent);
  if (kind === "execute") {
    complete &&= Boolean(command && cwd && raw && onlyKeys(raw, ["command", "cwd"]) &&
      (call.locations == null || Array.isArray(call.locations) && !call.locations.length));
  } else if (kind === "read" || kind === "delete") {
    complete &&= Boolean(detail.paths && (call.locations == null || locations && safeLocationShapes) &&
      (call.rawInput == null || raw && inputPaths && onlyKeys(raw, ["path", "paths"]) && !("path" in raw && "paths" in raw)) &&
      (!locations || !inputPaths || JSON.stringify(locations) === JSON.stringify(inputPaths)));
  } else complete = false;
  return bounded(detail, complete);
}

interface Held {
  readonly card: Card;
  readonly scope: Scope;
  readonly key: string;
  readonly grantId?: string;
  readonly denyId?: string;
  readonly signal: AbortSignal;
  readonly abort: () => void;
  readonly resolve: (value: Outcome) => void;
  readonly deadline: number;
  readonly cancelTimer: () => void;
}

interface Clock {
  now(): number;
  after(ms: number, task: () => void): () => void;
}
const clock: Clock = {
  now: () => performance.now(),
  after(ms, task) {
    const timer = setTimeout(task, ms);
    timer.unref();
    return () => clearTimeout(timer);
  },
};

/** Session-owned, memory-only proposals. Deletion, audit and resolution are
 * synchronous so devices compete for the same one-shot answer. */
export class AcpPermissions {
  readonly #held = new Map<string, Held>();
  readonly #seen = new Set<string>();
  readonly #receipts: AcpPermissionReceipt[] = [];
  #seenTurn?: number;

  constructor(readonly port: {
    generation: string;
    harness?: string;
    attended: boolean;
    open(): Scope | undefined;
    audit(receipt: AcpPermissionReceipt): void;
    changed(): void;
    fault(): void;
    clock?: Clock;
  }) {}

  get supported() { return this.port.attended; }
  receipts() { return [...this.#receipts]; }
  briefs(): CardBrief[] {
    return [...this.#held.values()].map(({ card: { id, kind, title, expires_at } }) => ({ id, kind, title, expires_at }));
  }
  cards(after?: string) {
    return { cards: [...this.#held.values()].map(held => held.card)
      .filter(card => after === undefined || this.#cursor(card) > after)
      .sort((a, b) => this.#cursor(a) < this.#cursor(b) ? -1 : 1) };
  }
  #cursor(card: Card) { return `${card.opened_at}/${card.id}`; }
  get #clock() { return this.port.clock ?? clock; }
  #abortReason(signal: AbortSignal): Reason {
    switch (signal.reason) {
      case "cancelled": return "cancelled";
      case "session_stopped": return "shutdown";
      case "transport_lost": return "agent_lost";
      default: return "turn_ended";
    }
  }

  hold(request: AcpPermissionRequest, signal: AbortSignal): Outcome | Promise<Outcome> {
    const scope = this.port.open();
    if (!scope || scope.sessionId !== request.sessionId || signal.aborted) return cancelled;
    const id = `acp-permission:${this.port.generation}:${randomUUID()}`;
    const deadline = this.#clock.now() + ACP_PERMISSION_TIMEOUT_MS;
    const stamp = Date.now();
    if (this.#seenTurn !== scope.turn) { this.#seenTurn = scope.turn; this.#seen.clear(); }
    const unique = (kind: "allow_once" | "reject_once") => {
      const offers = request.options.filter(option => option.kind === kind);
      return offers.length === 1 && request.options.filter(option => option.optionId === offers[0]!.optionId).length === 1
        ? offers[0]!.optionId : undefined;
    };
    const denyId = unique("reject_once");
    const deny: Outcome = denyId ? { outcome: "selected", optionId: denyId } : cancelled;
    const denyNow = (reason: Reason): Outcome => this.#audit(id, scope, "denied", reason) ? deny : cancelled;
    if (!this.port.attended) return denyNow("unattended");
    if (!(typeof request.requestId === "string" || Number.isSafeInteger(request.requestId))) return denyNow("details_unavailable");
    // Hash only for the bounded in-memory identity key. Do not persist peer IDs.
    const key = createHash("sha256").update(JSON.stringify([this.port.generation, scope.sessionId, scope.turn, request.requestId])).digest("hex");
    if (this.#seen.has(key)) return denyNow("duplicate_request");
    if (this.#seen.size >= MAX_REQUESTS_PER_TURN) return denyNow("request_limit");
    this.#seen.add(key);
    if (this.#held.size >= MAX_HELD) return denyNow("request_limit");

    const { detail, complete } = describe(this.port.harness, request);
    const grantId = complete && request.grantSafe ? unique("allow_once") : undefined;
    const options: CardQuestion["options"] = [
      ...(grantId ? [{ id: "allow_once", label: "Allow once", destructive: false }] : []),
      { id: "deny", label: "Deny", destructive: false },
    ];
    const card: Card = {
      id, kind: "permission", title: TITLE, opened_at: new Date(stamp).toISOString(),
      expires_at: new Date(stamp + ACP_PERMISSION_TIMEOUT_MS).toISOString(),
      body_more: !complete, permission: detail,
      questions: [{ text: "Choose whether to allow the proposed action once.", options, free_text: false, multi: false }],
    };
    const { promise, resolve } = Promise.withResolvers<Outcome>();
    const abort = () => this.#release(id, this.#abortReason(signal));
    const cancelTimer = this.#clock.after(Math.ceil(Math.max(0, deadline - this.#clock.now())), () => this.#release(id, "timeout"));
    this.#held.set(id, { card, scope, key, grantId, denyId, signal, abort, resolve, deadline, cancelTimer });
    signal.addEventListener("abort", abort, { once: true });
    this.port.changed();
    return promise;
  }

  answer(cardId: string, choice: Choice): { status: "answered" | "missing" | "expired" } {
    const held = this.#held.get(cardId);
    if (!held) return { status: this.#receipts.some(r => r.card_id === cardId && r.reason !== "owner") ? "expired" : "missing" };
    const scope = this.port.open();
    if (held.signal.aborted || scope?.sessionId !== held.scope.sessionId || scope.turn !== held.scope.turn || !this.#seen.has(held.key)) {
      this.#release(cardId, held.signal.aborted ? this.#abortReason(held.signal) : "turn_ended");
      return { status: "expired" };
    }
    if (this.#clock.now() >= held.deadline) {
      this.#release(cardId, "timeout");
      return { status: "expired" };
    }
    if (choice === "allow_once" && !held.grantId) throw new BridgeRefusal("invalid_card_answer", "Allow once was not offered for this request");
    if (!this.#release(cardId, "owner", choice)) throw new BridgeRefusal("permission_audit_failed", "Could not record the ACP permission decision");
    return { status: "answered" };
  }

  close(reason: "shutdown" | "agent_lost" | "cancelled" | "turn_ended"): void {
    for (const id of this.#held.keys()) this.#release(id, reason);
  }

  #release(id: string, reason: Reason, choice?: Choice): boolean {
    const held = this.#held.get(id);
    if (!held) return false;
    this.#held.delete(id);
    held.cancelTimer();
    held.signal.removeEventListener("abort", held.abort);
    const selected = choice === "allow_once" ? held.grantId :
      (reason === "owner" || reason === "timeout") ? held.denyId : undefined;
    const audited = this.#audit(id, held.scope, choice === "allow_once" ? "allow_once" : reason === "agent_lost" ? "expired" : "denied", reason);
    held.resolve(audited && selected ? { outcome: "selected", optionId: selected } : cancelled);
    return audited;
  }

  #audit(card_id: string, scope: Scope, decision: AcpPermissionReceipt["decision"], reason: Reason): boolean {
    const receipt: AcpPermissionReceipt = { card_id, turn: scope.turn, timestamp: new Date().toISOString(), decision, reason };
    try { this.port.audit(receipt); }
    catch {
      this.port.fault();
      return false;
    }
    this.#receipts.push(receipt);
    if (this.#receipts.length > MAX_RECEIPTS) this.#receipts.shift();
    this.port.changed();
    return true;
  }
}

export function registerAcpPermissions(registry: RemoteRegistry, permissions: AcpPermissions, questions?: AcpQuestions) {
  registry.register({ name: "cards", parse: ({ after }) => parseCursor(after), run: after => {
    const { cards } = permissions.cards(after);
    return { cards: [...cards, ...(questions?.cards(after) ?? [])].sort((a, b) =>
      a.opened_at < b.opened_at ? -1 : a.opened_at > b.opened_at ? 1 : a.id < b.id ? -1 : 1) };
  } });
  registry.register({ name: "card_answer", parse: args => {
    const { card, answers, dismiss = false, device } = args;
    if (!onlyKeys(args, ["card", "answers", "dismiss", "device"]) ||
        typeof card !== "string" || !/^[A-Za-z0-9._:-]{1,160}$/.test(card) ||
        (device !== undefined && (typeof device !== "string" || Buffer.byteLength(device) > 64))) {
      throw new BridgeRefusal("invalid_card_answer", "Expected one explicit ACP permission choice without text");
    }
    if (card.startsWith(ACP_QUESTION_PREFIX)) return { card, question: parseAcpQuestionAnswer(answers, dismiss) };
    if (dismiss !== false || !Array.isArray(answers) || answers.length !== 1) {
      throw new BridgeRefusal("invalid_card_answer", "Expected one explicit ACP permission choice without text");
    }
    const answer = record(answers[0]);
    const options = answer?.options;
    if (!answer || !onlyKeys(answer, ["options"]) || !Array.isArray(options) || options.length !== 1 ||
        (options[0] !== "allow_once" && options[0] !== "deny")) {
      throw new BridgeRefusal("invalid_card_answer", "Choose Allow once or Deny without text");
    }
    return { card, choice: options[0] as Choice };
  }, run: ({ card, choice, question }) => question === undefined
    ? permissions.answer(card, choice) : questions?.answer(card, question) ?? { status: "missing" } });
}
