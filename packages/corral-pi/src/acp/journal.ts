// Single-writer, append-only. An existing journal is never reopened for writing.
import { createHash } from "node:crypto";
import {
  closeSync, constants, fchmodSync, fsyncSync, fstatSync, lstatSync, openSync,
  readFileSync, readSync, realpathSync, renameSync, unlinkSync, writeSync,
} from "node:fs";
import { join } from "node:path";
import type { AcpPromptResult, AcpSessionUpdate } from "./session.ts";
import { boundResult, toolArguments, toolResultBody, type AcpToolFacts } from "./shape.ts";
import type { AcpPermissionReceipt } from "./permissions.ts";
import { actorId, recordableId, type AcpOptionReceipt, type AcpSessionSettings } from "./options.ts";
import { INITIAL_INPUT_PREFIX, type AcpHostSpec } from "./spec.ts";

export const ACP_RECORD_NAME = "acp-host.json";
export const ACP_TRANSCRIPT_NAME = "acp-transcript.jsonl";
export const ACP_RECORD_MAX_BYTES = 64 * 1024;
export const ACP_TRANSCRIPT_MAX_BYTES = 16 * 1024 * 1024;
export const ACP_INPUT_MAX_BYTES = 48 * 1024;
const MAX_ENTRY = 64 * 1024;
const MAX_RECEIPTS = 4096;
const MAX_PENDING = 32;
const INPUT_HEADROOM = 4096;
const MAX_TOOLS = 128;
const MAX_TEXT_ENTRIES = 256;
/** Encoded bytes of one journaled agent message (thinking plus text). */
const DRAFT_BYTES = 48 * 1024;
const RESULT_BYTES = 60 * 1024;
// Even after ordinary entries hit their limit, finish and invalidate the queue.
const SOFT_LIMIT = ACP_TRANSCRIPT_MAX_BYTES - 128 * 1024;
const INPUT_ID = /^[A-Za-z0-9._:-]{1,80}$/;

export type AcpInputStatus = "accepted" | "dispatching" | "completed" | "interrupted" | "delivery_unknown" | "withdrawn";
export interface AcpInputReceipt {
  readonly cmd_id: string;
  readonly status: AcpInputStatus;
  readonly turn?: number;
}

type Options = AcpHostSpec["options"];
export interface AcpNegotiatedSnapshot {
  readonly agent_session_id: string;
  readonly options?: Options;
  readonly settings?: AcpSessionSettings;
  readonly agent?: Readonly<{ pid: number; pgid: number; start?: string }>;
  readonly load_session?: boolean;
}

export interface AcpHostRecord extends Partial<AcpNegotiatedSnapshot> {
  readonly version: 1;
  readonly harness: "acp";
  readonly session_id: string;
  readonly instance_id: string;
  readonly generation: string;
  readonly pid: number;
  readonly host_start?: string;
  readonly role: AcpHostSpec["role"];
  readonly profile: string;
  readonly configured_harness?: string;
  readonly cwd: string;
  readonly socket: string;
  readonly interaction: AcpHostSpec["interaction"];
  readonly binding?: AcpHostSpec["binding"];
  readonly argv_sha256: string;
  readonly requested_options: Options;
  readonly status: "starting" | "ready" | "stopped" | "lost";
  readonly initial_admitted?: true;
  readonly writer_unexposed?: true;
  readonly active_input?: string;
  readonly last_input?: AcpInputReceipt;
}

type InputMetadata = Readonly<{ typed_at?: string; device?: string }>;
type Origin = "owner" | "auto" | "dispatch";
type Text = Readonly<{ type: "text"; text: string }>;
type Thinking = Readonly<{ type: "thinking"; thinking: string }>;
type Tool = Readonly<{ type: "toolCall"; id: string; name: string; arguments: Readonly<Record<string, unknown>> }>;
interface JournalMessage {
  readonly role: "user" | "assistant" | "toolResult";
  readonly content: readonly (Text | Thinking | Tool)[];
  readonly details?: Readonly<Record<string, unknown>>;
  readonly corralRequestId?: string;
  readonly corralInput?: InputMetadata & { origin: Origin };
  readonly corralReply?: Readonly<{ turn: number; message: number }>;
  readonly stopReason?: string;
  readonly acpStopReason?: string;
  readonly errorMessage?: string;
  readonly toolCallId?: string;
  readonly toolName?: string;
  readonly isError?: boolean;
}

export interface JournalEntry {
  readonly type: "message" | "session_info";
  readonly id: string;
  readonly parentId: string | null;
  readonly timestamp: string;
  readonly message?: JournalMessage;
  readonly acpReceipt?: AcpInputReceipt;
  readonly acpOptionReceipt?: AcpOptionReceipt;
  readonly acpSettings?: AcpSessionSettings;
  readonly acpPermissionReceipt?: AcpPermissionReceipt;
}

type EntryBody = Pick<JournalEntry, "message" | "acpReceipt" | "acpOptionReceipt" | "acpSettings" | "acpPermissionReceipt">;
interface Input {
  receipt: AcpInputReceipt;
  fingerprint: string;
  pending?: { text: string; origin: Origin; metadata: InputMetadata; reserve: number };
}
interface Active {
  id: string;
  turn: number;
  ordinal: number;
  textEntries: number;
  textDone: boolean;
  truncated: boolean;
  tools: Map<string, { name: string; kind: string; done: boolean; latest: AcpToolFacts }>;
  /** The agent message being streamed; journaled as one entry when it ends. */
  draft?: Draft;
}
interface Draft { ordinal: number; text: string; thinking: string; at: string; size: number }

/** What one session update did, in order: a journaled entry, or a streamed draft change. */
export type AcpJournalStep =
  | { kind: "entry"; entry: JournalEntry }
  | { kind: "open"; message: number; at: string }
  | { kind: "delta"; part: "text" | "thinking"; message: number; offset: number; text: string };

type Refusal = "journal_io" | "journal_invalid" | "journal_full" | "journal_not_ready" |
  "invalid_input" | "input_too_large" | "input_id_conflict" | "queue_full" | "invalid_turn";
export class AcpJournalRefusal extends Error {
  constructor(readonly reason: Refusal) { super(`ACP ${reason}`); }
}

const refuse = (reason: Refusal): never => { throw new AcpJournalRefusal(reason); };
const hash = (value: unknown) => createHash("sha256").update(JSON.stringify(value)).digest("hex");
const positive = (value: number) => Number.isSafeInteger(value) && value > 0;
const bytes = (text: string) => Buffer.byteLength(text);
const bounded = (text: unknown, max: number): text is string =>
  typeof text === "string" && text.length > 0 && !text.includes("\0") && bytes(text) <= max;
const slot = (value: string | undefined) => bounded(value, 4096) ? value : undefined;
function options(value: Options): Options {
  return { mode: slot(value.mode), model: slot(value.model), effort: slot(value.effort) };
}

function privateDir(dir: string): number {
  if (!dir.startsWith("/") || realpathSync(dir) !== dir) return refuse("journal_invalid");
  const fd = openSync(dir, constants.O_RDONLY | constants.O_DIRECTORY | constants.O_NOFOLLOW);
  try {
    const st = fstatSync(fd);
    if (!st.isDirectory() || st.uid !== process.getuid?.() || (st.mode & 0o7777) !== 0o700) return refuse("journal_invalid");
    return fd;
  } catch (error) { closeSync(fd); throw error; }
}

function exclusiveFile(path: string, flags = 0): number {
  const fd = openSync(path, constants.O_WRONLY | constants.O_CREAT | constants.O_EXCL | constants.O_NOFOLLOW | flags, 0o600);
  try { fchmodSync(fd, 0o600); return fd; }
  catch (error) { closeSync(fd); throw error; }
}

function writeAll(fd: number, data: Buffer): void {
  for (let at = 0; at < data.length;) {
    const used = writeSync(fd, data, at, data.length - at, null);
    if (used <= 0) return refuse("journal_io");
    at += used;
  }
  fsyncSync(fd);
}

function exists(path: string): boolean {
  try { lstatSync(path); return true; }
  catch (error) { if ((error as NodeJS.ErrnoException).code === "ENOENT") return false; throw error; }
}

function hostStart(pid: number): string | undefined {
  if (process.platform !== "linux") return;
  try {
    const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
    // Field 2, comm, is parenthesized and may itself contain spaces and ')'.
    const end = stat.lastIndexOf(")");
    const start = end > 0 ? stat.slice(end + 2).split(" ")[19] : undefined;
    return start && /^[0-9]{1,32}$/.test(start) ? start : undefined;
  } catch { return undefined; }
}

export class AcpJournal {
  readonly transcriptPath: string;
  readonly generation: string;
  readonly #recordPath: string;
  readonly #tempPath: string;
  readonly #entryPrefix: string;
  readonly #inputs = new Map<string, Input>();
  #active?: Active;
  #bytes = 0;
  #entrySeq = 0;
  #pending = 0;
  #reserved = 0;
  #lastTurn = 0;
  #leaf: string | null = null;
  #closed = false;
  #ioFailed = false;

  private constructor(dir: string, private readonly dirFd: number, private readonly fd: number, private record: AcpHostRecord) {
    this.transcriptPath = join(dir, ACP_TRANSCRIPT_NAME);
    this.#recordPath = join(dir, ACP_RECORD_NAME);
    this.#tempPath = join(dir, ".acp-host.json.tmp");
    this.generation = record.generation;
    this.#entryPrefix = `acp-${hash(this.generation).slice(0, 32)}-`;
  }

  static create(spec: AcpHostSpec, host: { instance_id: string; pid: number }): AcpJournal {
    if (!INPUT_ID.test(host.instance_id) || host.pid !== process.pid) return refuse("journal_invalid");
    const record: AcpHostRecord = {
      version: 1, harness: "acp", session_id: spec.sessionId,
      instance_id: host.instance_id, generation: host.instance_id, pid: host.pid, host_start: hostStart(host.pid),
      role: spec.role, profile: spec.profile, configured_harness: spec.harness, cwd: spec.cwd, socket: spec.socket, interaction: spec.interaction,
      binding: spec.binding,
      argv_sha256: hash(spec.argv), requested_options: options(spec.options), status: "starting",
    };
    let dirFd: number | undefined;
    let fd: number | undefined;
    try {
      dirFd = privateDir(spec.dir);
      const journalPath = join(spec.dir, ACP_TRANSCRIPT_NAME);
      const recordPath = join(spec.dir, ACP_RECORD_NAME);
      if (exists(journalPath) || exists(recordPath) || exists(join(spec.dir, ".acp-host.json.tmp"))) return refuse("journal_invalid");
      // Exclusive marker first, so a second creator never gets a writable host.
      const data = recordBytes(record);
      const marker = exclusiveFile(recordPath);
      try { writeAll(marker, data); }
      finally { closeSync(marker); }
      fsyncSync(dirFd);
      fd = exclusiveFile(journalPath, constants.O_APPEND);
      fsyncSync(fd);
      fsyncSync(dirFd);
      return new AcpJournal(spec.dir, dirFd, fd, record);
    } catch (error) {
      if (fd !== undefined) closeSync(fd);
      if (dirFd !== undefined) closeSync(dirFd);
      if (error instanceof AcpJournalRefusal) throw error;
      return refuse("journal_io");
    }
  }

  ready(snapshot: AcpNegotiatedSnapshot): void {
    if (this.#closed || this.record.status !== "starting") return refuse("journal_not_ready");
    if (this.#ioFailed) return refuse("journal_io");
    const { agent_session_id, agent } = snapshot;
    if (!bounded(agent_session_id, 4096) || (agent && (!positive(agent.pid) || !positive(agent.pgid) ||
        agent.start !== undefined && !/^[0-9]{1,32}$/.test(agent.start)))) return refuse("journal_invalid");
    this.#replace({ ...this.record, status: "ready", agent_session_id,
      options: snapshot.options ? options(snapshot.options) : undefined,
      settings: snapshot.settings,
      agent: agent ? { pid: agent.pid, pgid: agent.pgid, start: agent.start } : undefined,
      load_session: snapshot.load_session === true,
    });
  }

  settingsChanged(snapshot: AcpNegotiatedSnapshot): void {
    this.#requireReady();
    if (snapshot.agent_session_id !== this.record.agent_session_id || !snapshot.settings) return refuse("journal_invalid");
    this.#replace({ ...this.record, options: snapshot.options ? options(snapshot.options) : undefined,
      settings: snapshot.settings });
  }

  optionChanged(receipt: AcpOptionReceipt, snapshot: AcpNegotiatedSnapshot): void {
    this.#requireReady();
    const { actor, config_id, old_value, new_value } = receipt;
    if (this.#active || this.#pending || !actorId(actor) || !recordableId(config_id) || !recordableId(old_value) ||
        !recordableId(new_value) || snapshot.agent_session_id !== this.record.agent_session_id ||
        snapshot.settings?.options.find(option => option.id === config_id)?.current_value !== new_value ||
        this.record.settings?.options.find(option => option.id === config_id)?.current_value !== old_value) return refuse("journal_invalid");
    this.#append([{ acpOptionReceipt: { actor, config_id, old_value, new_value }, acpSettings: snapshot.settings }], SOFT_LIMIT);
    this.settingsChanged(snapshot);
  }

  permissionDecision(receipt: AcpPermissionReceipt): void {
    this.#requireReady();
    const { card_id, turn, timestamp, decision, reason } = receipt;
    if (!/^[A-Za-z0-9._:-]{1,256}$/.test(card_id) || !positive(turn) || this.#active?.turn !== turn ||
        !/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z$/.test(timestamp) ||
        !["allow_once", "denied", "expired"].includes(decision) ||
        !["owner", "unattended", "details_unavailable", "request_limit", "duplicate_request", "timeout", "cancelled",
          "shutdown", "agent_lost", "turn_ended"].includes(reason)) return refuse("journal_invalid");
    this.#append([{ acpPermissionReceipt: { card_id, turn, timestamp, decision, reason } }], SOFT_LIMIT - this.#reserved);
  }

  get canAccept(): boolean {
    // Leave enough for a small prompt and an acceptance record with any valid ID.
    return !this.#closed && !this.#ioFailed && this.record.status === "ready" &&
      this.#inputs.size < MAX_RECEIPTS && this.#pending < MAX_PENDING &&
      this.#bytes + this.#reserved + INPUT_HEADROOM + 512 <= SOFT_LIMIT;
  }

  receipt(cmdId: string): AcpInputReceipt | undefined { return this.#inputs.get(cmdId)?.receipt; }

  /** `identity` names any non-text payload (image digests), so the same text without it is a conflict. */
  accept(cmdId: string, text: string, origin: Origin = "owner", metadata?: InputMetadata,
    identity?: unknown): { fresh: boolean; receipt: AcpInputReceipt } {
    if (typeof cmdId !== "string" || !INPUT_ID.test(cmdId) || typeof text !== "string" || !text.trim() ||
        !text.isWellFormed()) return refuse("invalid_input");
    if (origin === "dispatch") {
      const binding = this.record.binding;
      if (this.record.role !== "worker" || !binding || cmdId !== INITIAL_INPUT_PREFIX + binding.run) return refuse("invalid_input");
      if (this.#closed || this.record.status !== "starting") return refuse("journal_not_ready");
      if (this.#ioFailed) return refuse("journal_io");
    } else {
      if (cmdId.startsWith(INITIAL_INPUT_PREFIX) || (origin !== "owner" && origin !== "auto")) return refuse("invalid_input");
      this.#requireReady();
    }
    // Leave space for the message fields, including worst-case serialized tags.
    if (bytes(text) > ACP_INPUT_MAX_BYTES) return refuse("input_too_large");
    const encoded = bytes(JSON.stringify(text));
    if (encoded > ACP_INPUT_MAX_BYTES) return refuse("input_too_large");
    const fingerprint = hash(identity === undefined ? [origin, text] : [origin, text, identity]);
    const current = this.#inputs.get(cmdId);
    if (current) {
      if (current.fingerprint !== fingerprint) return refuse("input_id_conflict");
      return { fresh: false, receipt: current.receipt };
    }
    if (this.#inputs.size >= MAX_RECEIPTS) return refuse("journal_full");
    if (this.#pending >= MAX_PENDING) return refuse("queue_full");
    const reserve = encoded + INPUT_HEADROOM;
    const receipt = frozenReceipt(cmdId, "accepted");
    this.#append([{ acpReceipt: receipt }], SOFT_LIMIT - this.#reserved - reserve);
    this.#pending++;
    this.#reserved += reserve;
    this.#inputs.set(cmdId, { receipt, fingerprint, pending: { text, origin, reserve, metadata: {
      typed_at: bounded(metadata?.typed_at, 64) ? metadata.typed_at : undefined,
      device: bounded(metadata?.device, 64) ? metadata.device : undefined,
    } } });
    return { fresh: true, receipt };
  }

  /** Persist the dispatch decision and acknowledgment BEFORE invoking session/prompt. */
  begin(cmdId: string, turn: number): JournalEntry {
    this.#requireReady();
    const input = this.#inputs.get(cmdId);
    const pending = input?.pending;
    if (!input || !pending || this.#active || !positive(turn) || turn <= this.#lastTurn) return refuse("invalid_turn");
    const receipt = frozenReceipt(cmdId, "dispatching", turn);
    const [entry] = this.#append([{ acpReceipt: receipt, message: {
      role: "user", content: [{ type: "text", text: pending.text }],
      corralRequestId: cmdId, corralInput: { ...pending.metadata, origin: pending.origin },
    } }], ACP_TRANSCRIPT_MAX_BYTES - this.#reserved + pending.reserve);
    this.#consume(input, receipt);
    this.#lastTurn = turn;
    this.#active = { id: cmdId, turn, ordinal: 0, textEntries: 0, textDone: false, truncated: false, tools: new Map() };
    this.#replace({ ...this.record, active_input: cmdId, last_input: receipt });
    return entry!;
  }

  initialSent(cmdId: string): void {
    this.#requireReady();
    if (this.record.role !== "worker" || cmdId !== INITIAL_INPUT_PREFIX + this.record.binding?.run ||
        this.#active?.id !== cmdId) return refuse("invalid_turn");
    this.#replace({ ...this.record, initial_admitted: true });
  }

  withdraw(cmdId: string): boolean {
    this.#requireReady();
    const input = this.#inputs.get(cmdId);
    if (!input?.pending) return false;
    const receipt = frozenReceipt(cmdId, "withdrawn");
    this.#append([{ acpReceipt: receipt }]);
    this.#consume(input, receipt);
    return true;
  }

  toolId(agentToolId: string): string {
    if (!this.#active) return refuse("invalid_turn");
    return `acp:${hash([this.generation, this.#active.turn, agentToolId])}`;
  }

  /** The streamed agent message not yet journaled, if any. */
  get openDraft(): Readonly<{ ordinal: number; at: string; text: string; thinking: string }> | undefined {
    const draft = this.#active?.draft;
    return draft && { ordinal: draft.ordinal, at: draft.at, text: draft.text, thinking: draft.thinking };
  }

  update(update: AcpSessionUpdate): AcpJournalStep[] {
    this.#requireReady();
    const turn = this.#active;
    if (!turn) return [];
    const steps: AcpJournalStep[] = [];
    try {
      if (update.kind === "text" || update.kind === "thinking") {
        if (!update.text || turn.textDone) return [];
        const part = update.kind;
        // Thinking after text starts the agent's next message.
        if (part === "thinking" && turn.draft?.text) steps.push(...this.#flush(turn));
        for (const piece of textParts(update.text, DRAFT_BYTES)) {
          if (turn.textDone) break;
          if (turn.draft && turn.draft.size + piece.size > DRAFT_BYTES) steps.push(...this.#flush(turn));
          if (turn.textDone) break;
          if (!turn.draft) {
            const draft = turn.draft = { ordinal: turn.ordinal + 1, text: "", thinking: "", at: new Date().toISOString(), size: 0 };
            steps.push({ kind: "open", message: draft.ordinal, at: draft.at });
          }
          const draft = turn.draft;
          const prior = part === "text" ? draft.text : draft.thinking;
          steps.push({ kind: "delta", part, message: draft.ordinal, offset: bytes(prior), text: piece.text });
          if (part === "text") draft.text += piece.text;
          else draft.thinking += piece.text;
          draft.size += piece.size;
        }
        return steps;
      }
      const call = this.toolId(update.toolCallId);
      const old = turn.tools.get(call);
      if (old?.done) return [];
      if (!old && turn.tools.size >= MAX_TOOLS) {
        // Past the limit, untracked tools are ignored and leave the open message alone.
        return turn.truncated ? [] : [...this.#flush(turn), ...this.#truncate(turn)];
      }
      const { kind: _kind, toolCallId: _id, status, ...facts } = update;
      const kind = old?.kind ?? update.toolKind ?? "other";
      const latest: AcpToolFacts = { ...old?.latest, ...facts };
      const name = old?.name ?? `acp_${kind}`;
      const done = status === "completed" || status === "failed";
      if (old && !done) {
        // Progress journals nothing, so it must not split the agent's open message.
        old.latest = latest;
        return [];
      }
      steps.push(...this.#flush(turn));
      const messages: JournalMessage[] = [];
      if (!old) messages.push({ role: "assistant", content: [{ type: "toolCall", id: call, name, arguments: toolArguments(latest, kind) }] });
      if (done) {
        messages.push({ role: "toolResult", toolCallId: call, toolName: name, isError: status === "failed",
          ...boundResult(toolResultBody(latest, kind), RESULT_BYTES) });
      }
      const entries = this.#appendReplies(turn, messages);
      turn.tools.set(call, { name, kind, done, latest });
      return [...steps, ...entries.map(entry => ({ kind: "entry" as const, entry }))];
    } catch (error) {
      if (error instanceof AcpJournalRefusal && error.reason === "journal_full") {
        turn.draft = undefined;
        if (update.kind !== "tool") turn.textDone = true;
        return [...steps, ...this.#truncate(turn)];
      }
      throw error;
    }
  }

  /** Journal the streamed agent message, if any, before the turn's final entry. */
  flush(): AcpJournalStep[] {
    this.#requireReady();
    const turn = this.#active;
    if (!turn) return [];
    try { return this.#flush(turn); }
    catch (error) {
      if (error instanceof AcpJournalRefusal && error.reason === "journal_full") return this.#truncate(turn);
      throw error;
    }
  }

  finish(result: AcpPromptResult): JournalEntry {
    this.#requireReady();
    return this.#finish(result);
  }

  #flush(turn: Active): AcpJournalStep[] {
    const draft = turn.draft;
    if (!draft) return [];
    turn.draft = undefined;
    const content: (Text | Thinking)[] = [];
    if (draft.thinking) content.push({ type: "thinking", thinking: draft.thinking });
    if (draft.text) content.push({ type: "text", text: draft.text });
    if (!content.length) return [];
    const steps: AcpJournalStep[] = this.#appendReplies(turn, [{ role: "assistant", content }])
      .map(entry => ({ kind: "entry", entry }));
    turn.textEntries++;
    if (turn.textEntries >= MAX_TEXT_ENTRIES) {
      turn.textDone = true;
      steps.push(...this.#truncate(turn));
    }
    return steps;
  }

  close(status: "stopped" | "lost", writerUnexposed = false): void {
    if (this.#closed) return;
    try {
      if (this.#ioFailed) return refuse("journal_io");
      if (this.#active) this.#finish({ kind: "lost", reason: "transport_lost" });
      const interrupted = [...this.#inputs.values()].filter(input => input.pending).map(input => ({
        input, receipt: frozenReceipt(input.receipt.cmd_id, "interrupted"),
      }));
      this.#append(interrupted.map(({ receipt }) => ({ acpReceipt: receipt })));
      for (const { input, receipt } of interrupted) this.#consume(input, receipt);
      this.#replace({ ...this.record, status,
        ...(status === "stopped" && writerUnexposed && this.record.role === "worker" ? { writer_unexposed: true } : {}),
      });
    } finally {
      this.#closed = true;
      try { closeSync(this.fd); } finally { closeSync(this.dirFd); }
    }
  }

  #finish(result: AcpPromptResult): JournalEntry {
    const turn = this.#active;
    const input = turn && this.#inputs.get(turn.id);
    if (!turn || !input) return refuse("invalid_turn");
    try { this.#flush(turn); }
    catch (error) {
      if (!(error instanceof AcpJournalRefusal && error.reason === "journal_full")) throw error;
      this.#truncate(turn);
    }
    const kind = result.kind === "completed" ? "completed" :
      result.kind === "interrupted" && result.reason === "cancelled" ? "interrupted" : "delivery_unknown";
    const receipt = frozenReceipt(turn.id, kind, turn.turn);
    // A stop reason or a receipt is not a Corral task outcome.
    const [entry] = this.#append([{ acpReceipt: receipt, message: {
      role: "assistant", content: [], corralReply: { turn: turn.turn, message: turn.ordinal + 1 },
      stopReason: result.kind === "completed" ? result.stopReason : "aborted",
      acpStopReason: result.kind === "completed" ? result.stopReason : result.reason,
      ...(kind === "delivery_unknown" ? { errorMessage: "ACP turn interrupted; input delivery unknown." } :
        kind === "interrupted" ? { errorMessage: "ACP turn cancelled." } : {}),
    } }]);
    this.#active = undefined;
    input.receipt = receipt;
    this.#replace({ ...this.record, active_input: undefined, last_input: receipt });
    return entry!;
  }

  #truncate(turn: Active): AcpJournalStep[] {
    if (turn.truncated) return [];
    turn.draft = undefined;
    const entries = this.#appendReplies(turn, [{ role: "assistant", content: [{ type: "text", text: "[ACP output omitted at the journal limit]" }] }], false);
    turn.truncated = true;
    return entries.map(entry => ({ kind: "entry", entry }));
  }

  #appendReplies(turn: Active, messages: JournalMessage[], soft = true): JournalEntry[] {
    const entries = this.#append(messages.map((message, index) => ({ message: { ...message,
      corralReply: { turn: turn.turn, message: turn.ordinal + index + 1 },
    } })), soft ? SOFT_LIMIT - this.#reserved : undefined);
    turn.ordinal += entries.length;
    return entries;
  }

  #consume(input: Input, receipt: AcpInputReceipt): void {
    this.#pending--;
    this.#reserved -= input.pending!.reserve;
    input.pending = undefined;
    input.receipt = receipt;
  }

  #requireReady(): void {
    if (this.#closed || this.record.status !== "ready") return refuse("journal_not_ready");
    if (this.#ioFailed) return refuse("journal_io");
  }

  #append(bodies: EntryBody[], limit = ACP_TRANSCRIPT_MAX_BYTES): JournalEntry[] {
    if (!bodies.length) return [];
    if (this.#closed || this.#ioFailed) return refuse("journal_io");
    const timestamp = new Date().toISOString();
    let leaf = this.#leaf;
    const lines: Buffer[] = [];
    let total = 0;
    const entries = bodies.map((body, index): JournalEntry => {
      const id = `${this.#entryPrefix}${this.#entrySeq + index + 1}`;
      const entry = { type: body.message ? "message" : "session_info", id, parentId: leaf, timestamp, ...body } as const;
      const line = Buffer.from(JSON.stringify(entry) + "\n");
      if (line.length > MAX_ENTRY) return refuse("journal_full");
      total += line.length;
      lines.push(line);
      leaf = id;
      return entry;
    });
    if (total + this.#bytes > limit) return refuse("journal_full");
    try { writeAll(this.fd, Buffer.concat(lines, total)); }
    catch { this.#ioFailed = true; return refuse("journal_io"); }
    this.#bytes += total;
    this.#leaf = leaf;
    this.#entrySeq += entries.length;
    return entries;
  }

  #replace(record: AcpHostRecord): void {
    let made = false;
    try {
      const data = recordBytes(record);
      const tmp = exclusiveFile(this.#tempPath);
      made = true;
      try { writeAll(tmp, data); } finally { closeSync(tmp); }
      renameSync(this.#tempPath, this.#recordPath);
      made = false;
      fsyncSync(this.dirFd);
      this.record = record;
    } catch {
      this.#ioFailed = true;
      if (made) try { unlinkSync(this.#tempPath); } catch { /* Leave the exclusive marker in place. */ }
      return refuse("journal_io");
    }
  }
}

function frozenReceipt(cmd_id: string, status: AcpInputStatus, turn?: number): AcpInputReceipt {
  return Object.freeze({ cmd_id, status, ...(turn === undefined ? {} : { turn }) });
}

function recordBytes(record: AcpHostRecord): Buffer {
  const data = Buffer.from(JSON.stringify(record) + "\n");
  if (data.length > ACP_RECORD_MAX_BYTES) return refuse("journal_invalid");
  return data;
}

/** Split text into pieces of at most `max` JSON-encoded bytes, at code point boundaries. */
function textParts(input: string, max: number): { text: string; size: number }[] {
  const parts: { text: string; size: number }[] = [];
  let part = "", used = 0;
  for (const point of input) {
    const size = bytes(JSON.stringify(point)) - 2;
    if (used + size > max) {
      parts.push({ text: part, size: used });
      part = "";
      used = 0;
    }
    part += point;
    used += size;
  }
  if (part) parts.push({ text: part, size: used });
  return parts;
}

// Read-only crash inspection; production daemon consumers page the same records
// directly. Only the final unterminated line can be ignored safely.
export function readAcpJournal(dir: string): { record: AcpHostRecord; receipts: ReadonlyMap<string, AcpInputReceipt> } {
  let dirFd: number | undefined;
  try {
    dirFd = privateDir(dir);
    const raw = readPrivate(join(dir, ACP_RECORD_NAME), ACP_RECORD_MAX_BYTES);
    const record = JSON.parse(raw.toString("utf8")) as AcpHostRecord;
    if (!record || record.version !== 1 || record.harness !== "acp" || typeof record.generation !== "string" ||
        !INPUT_ID.test(record.generation) || record.instance_id !== record.generation) return refuse("journal_invalid");
    const data = readPrivate(join(dir, ACP_TRANSCRIPT_NAME), ACP_TRANSCRIPT_MAX_BYTES);
    const receipts = new Map<string, AcpInputReceipt>();
    for (let offset = 0; offset < data.length;) {
      const end = data.indexOf(10, offset);
      if (end < 0) break;
      if (end - offset >= MAX_ENTRY) return refuse("journal_invalid");
      const entry = JSON.parse(data.toString("utf8", offset, end)) as JournalEntry;
      offset = end + 1;
      const next = entry.acpReceipt;
      if (!next) continue;
      if (typeof next.cmd_id !== "string" || !INPUT_ID.test(next.cmd_id) ||
          (next.turn !== undefined && !positive(next.turn))) return refuse("journal_invalid");
      const before = receipts.get(next.cmd_id);
      if (!receiptFollows(before, next) || (!before && receipts.size >= MAX_RECEIPTS)) return refuse("journal_invalid");
      receipts.set(next.cmd_id, frozenReceipt(next.cmd_id, next.status, next.turn));
    }
    for (const [id, receipt] of receipts) {
      if (receipt.status === "accepted") receipts.set(id, frozenReceipt(id, "interrupted"));
      if (receipt.status === "dispatching") receipts.set(id, frozenReceipt(id, "delivery_unknown", receipt.turn));
    }
    return { record, receipts };
  } catch (error) {
    if (error instanceof AcpJournalRefusal) throw error;
    return refuse("journal_io");
  } finally { if (dirFd !== undefined) closeSync(dirFd); }
}

function receiptFollows(before: AcpInputReceipt | undefined, next: AcpInputReceipt): boolean {
  if (!before) return next.status === "accepted" && next.turn === undefined;
  if (before.status === "accepted") {
    return next.status === "dispatching" ? next.turn !== undefined :
      (next.status === "interrupted" || next.status === "withdrawn") && next.turn === undefined;
  }
  return before.status === "dispatching" && before.turn === next.turn &&
    (next.status === "completed" || next.status === "interrupted" || next.status === "delivery_unknown");
}

function readPrivate(path: string, limit: number): Buffer {
  const fd = openSync(path, constants.O_RDONLY | constants.O_NONBLOCK | constants.O_NOFOLLOW);
  try {
    const st = fstatSync(fd);
    if (!st.isFile() || st.nlink !== 1 || st.uid !== process.getuid?.() || (st.mode & 0o7777) !== 0o600 || st.size > limit) {
      return refuse("journal_invalid");
    }
    const data = Buffer.allocUnsafe(st.size);
    for (let used = 0; used < st.size;) {
      const read = readSync(fd, data, used, st.size - used, null);
      if (!read) return refuse("journal_invalid");
      used += read;
    }
    return data;
  } finally { closeSync(fd); }
}
