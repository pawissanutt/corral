import { createHash } from "node:crypto";
import { BridgeRefusal, type SessionInput, type SubmitResult } from "../bridge/protocol.ts";
import { attachmentNote, loadOwnerAttachments, readOwnerImages } from "../host/owner-attachments.ts";
import type { Activity } from "../host/remote/state.ts";
import type { LiveInput } from "../host/remote/input.ts";
import { AcpJournalRefusal, type AcpInputReceipt, type AcpJournal, type AcpJournalStep, type JournalEntry } from "./journal.ts";
import type { AcpPromptImage, AcpPromptResult, AcpSession, AcpSessionUpdate } from "./session.ts";
import { type AcpLive, type AcpOpenTurn, QUEUED_IMAGES, USE_QUEUE, queuePreview } from "./state.ts";
import { INITIAL_INPUT_PREFIX } from "./spec.ts";

const QUEUE_MAX = 8;
const QUEUE_BYTES = 128 * 1024;
const UPLOAD_MAX_COUNT = 4;
const IMAGE_TOTAL_BYTES = 6 * 1024 * 1024;
const TEXT_TOTAL_BYTES = 64 * 1024;
const LIVE_TEXT_BYTES = 1024;
const OPEN_TAIL_BYTES = 8 * 1024;
const LOST = "delivery unknown; this input will not be replayed";
const refused = (reason: string): SubmitResult => ({ disposition: "rejected", reason });

/** The last at most `max` UTF-8 bytes of `text`, and how many bytes were skipped. */
function utf8Tail(text: string, max: number): { text: string; skipped: number } {
  const bytes = Buffer.from(text, "utf8");
  let start = Math.max(0, bytes.length - max);
  while (start < bytes.length && ((bytes[start] ?? 0) & 0xc0) === 0x80) start++;
  return { text: bytes.subarray(start).toString("utf8"), skipped: start };
}

/** A JSON prefix of tool arguments within the live payload bound. */
function argumentsText(value: unknown): Record<string, unknown> {
  const json = JSON.stringify(value);
  if (json === undefined) return {};
  const bytes = Buffer.from(json, "utf8");
  if (bytes.length <= LIVE_TEXT_BYTES) return { args: json };
  let end = LIVE_TEXT_BYTES;
  while (end > 0 && ((bytes[end] ?? 0) & 0xc0) === 0x80) end--;
  return { args: bytes.subarray(0, end).toString("utf8"), args_truncated: true };
}

interface Queued {
  id: string;
  /** The journaled owner text and optional attachment metadata. */
  text: string;
  bytes: number;
  /** Only immediate prompts can carry uploads, and file bodies never enter the journal. */
  images: AcpPromptImage[];
  promptText?: string;
}
interface Active {
  readonly id: string;
  readonly turn: number;
  activity: Activity;
  open: AcpOpenTurn;
  readonly tools: Map<string, { name: string; status?: string }>;
}

/** The only path from a bridge input to the agent. All admission and queue changes
 * are serialized in the JS thread; no await separates the fsynced receipt and begin. */
export class AcpInputs {
  #queue: Queued[] = [];
  #bytes = 0;
  #turn = 0;
  #active?: Active;
  #running?: Promise<void>;
  #enabled = false;
  #lastError?: string;
  #initialAdmitted = false;
  #initialAck?: (result: SubmitResult) => void;

  constructor(readonly journal: AcpJournal, readonly session: AcpSession, readonly live: AcpLive,
    readonly fault: () => void, readonly initialId?: string, readonly runtimeDir?: string,
    readonly allowTextFiles = false) {}

  get initialAdmitted() { return this.#initialAdmitted; }
  get acceptsOwner() { return this.#enabled && (!this.initialId || this.initialAdmitted); }

  enable() { this.#enabled = true; }
  get turn() { return this.#turn; }
  get activity() { return this.#active?.activity; }
  get open(): AcpOpenTurn | undefined {
    const open = this.#active?.open;
    const draft = this.journal.openDraft;
    if (!open || !draft) return open;
    // A reconnecting reader resumes the streamed message from these tails.
    const text = utf8Tail(draft.text, OPEN_TAIL_BYTES);
    const thinking = utf8Tail(draft.thinking, OPEN_TAIL_BYTES);
    return { ...open, text: text.text, text_offset: text.skipped, thinking: thinking.text, thinking_offset: thinking.skipped };
  }
  get permissionTurn() {
    // Never bind an agent permission request to a follow-up, a cancelled
    // turn, or a prompt that already completed but has not been journaled yet.
    return this.#enabled && this.session.state === "prompting" ? this.#active?.turn : undefined;
  }
  get optionIdle() {
    return this.acceptsOwner && this.session.state === "idle" && !this.#active && !this.#queue.length;
  }
  get lastError() { return this.#lastError; }
  get storageFull() { return !this.journal.canAccept; }
  get canQueue() { return this.#queue.length < QUEUE_MAX && this.#bytes < QUEUE_BYTES; }
  queue(limit = QUEUE_MAX) { return this.#queue.slice(0, limit).map(({ id, text }) => queuePreview(id, text)); }

  queueState(limit: number) {
    const items = this.#queue.slice(0, limit).map(({ id, text }, index) => {
      const { key: item, policy: mode, ...view } = queuePreview(id, text);
      return { ...view, item, mode, position: index + 1, state: "queued",
        text_sha256: createHash("sha256").update(text).digest("hex") };
    });
    return { available: this.#enabled, items, more: items.length < this.#queue.length };
  }

  #input(event: LiveInput) { this.live.events.emit("live_input", event); }
  #queueChanged() {
    this.live.events.emit("live_queue", { steer: 0, follow_up: this.#queue.length });
    this.live.changed();
  }

  #duplicate(receipt: AcpInputReceipt): SubmitResult {
    switch (receipt.status) {
      case "accepted": return this.#queue.some(item => item.id === receipt.cmd_id)
        ? { disposition: "queued" } : refused("input is no longer queued; it will not be replayed");
      case "dispatching":
      case "completed": return { disposition: "started", turn: receipt.turn };
      case "delivery_unknown": return refused(LOST);
      case "interrupted": return receipt.turn === undefined ? refused("input was interrupted before dispatch")
        : { disposition: "started", turn: receipt.turn, reason: "input turn was interrupted" };
      case "withdrawn": return refused("input was withdrawn");
    }
  }

  submit(input: SessionInput, requestId: string): SubmitResult {
    const id = input.inputId ?? requestId;
    const reject = (reason: string): SubmitResult => {
      if (!this.journal.receipt(id)) this.#input({ input: id, state: "rejected", reason });
      return refused(reason);
    };
    if (id.startsWith(INITIAL_INPUT_PREFIX)) return refused("reserved ACP initial input ID");
    if (this.initialId && !this.initialAdmitted) return reject("waiting for the bound ACP worker's initial input");
    if (input.origin !== "owner") return reject("ACP automation is not supported");
    if (input.to !== undefined) return reject("ACP delegated sessions are not supported");
    const attachments = input.attachments ?? [];
    if (attachments.length && this.initialId) return reject("ACP task workers accept text only");
    if (attachments.some(item => item.kind === "link")) return reject("ACP attachments must be owner uploads");
    const hasFiles = attachments.some(item => item.kind === "file");
    const hasImages = attachments.some(item => item.kind === "image");
    if (hasFiles && !this.allowTextFiles) return reject("Text file attachments require attended ACP Build or Code");
    if (hasImages && !this.session.negotiated?.prompt_image) return reject("This ACP agent does not accept image input");
    const bytesOf = (kind: "file" | "image") => attachments.reduce((sum, item) => sum + (item.kind === kind ? item.bytes ?? 0 : 0), 0);
    if (attachments.length > UPLOAD_MAX_COUNT || bytesOf("image") > IMAGE_TOTAL_BYTES) {
      return reject(hasFiles ? "ACP accepts at most 4 uploads and 6 MiB of images in total" : "ACP accepts at most 4 images, 6 MiB in total");
    }
    if (bytesOf("file") > TEXT_TOTAL_BYTES) return reject("ACP accepts at most 64 KiB of text files in total");
    if (!input.text.isWellFormed() || (!input.text.trim() && !attachments.length)) return reject("expected nonblank Unicode text");
    const text = input.text + (attachments.length ? attachmentNote(attachments) : "");
    // Typed text that copies the note is not a retry of an upload input.
    const identity = attachments.length ? attachments.map(item => [item.kind, item.media_type, item.bytes, item.sha256]) : undefined;
    const bytes = Buffer.byteLength(text);
    try {
      const prior = this.journal.receipt(id);
      if (prior) {
        // Validate the immutable payload even on an idle retry, while the queue is
        // full, or during shutdown. No duplicate is authorized for dispatch.
        return this.#duplicate(this.journal.accept(id, text, input.origin, undefined, identity).receipt);
      }
      if (!this.#enabled) return reject("ACP input is not available");
      if (!this.#active && this.session.state !== "idle") return reject("ACP session is not idle");
      if (this.storageFull) return reject("journal_full");
      if (this.#active && input.busyPolicy !== "follow_up") {
        return reject(input.busyPolicy === "steer" ? USE_QUEUE : "an ACP turn is open");
      }
      if (this.#active && attachments.length) return reject(hasFiles ? "Send text files when the ACP turn ends" : QUEUED_IMAGES);
      if (this.#active && (this.#queue.length >= QUEUE_MAX || this.#bytes + bytes > QUEUE_BYTES)) {
        return reject("the ACP follow-up queue is full");
      }
      let images: AcpPromptImage[] = [];
      let promptText: string | undefined;
      if (attachments.length) {
        if (!this.runtimeDir) return reject("ACP attachments are unavailable");
        try {
          images = readOwnerImages(this.runtimeDir, attachments.filter(item => item.kind === "image"));
          if (hasFiles) {
            promptText = text;
            for (const file of attachments.filter(item => item.kind === "file")) {
              const note = attachmentNote([file]);
              const loaded = loadOwnerAttachments(this.runtimeDir, [file], undefined).text;
              // The single-file projection starts with the same metadata note;
              // append only its fenced body to keep all metadata at the front.
              if (!loaded.startsWith(note + "\n")) return reject("ACP attachment note is inconsistent");
              promptText += loaded.slice(note.length);
            }
          }
        } catch (error) {
          if (error instanceof BridgeRefusal) return reject(error.reason);
          throw error;
        }
      }
      const { fresh, receipt } = this.journal.accept(id, text, input.origin, {
        typed_at: input.typedAt, device: input.device,
      }, identity);
      if (!fresh) return this.#duplicate(receipt);
      this.#input({ input: id, state: "accepted" });
      const item = { id, text, bytes, images, promptText };
      if (!this.#active) {
        try { return this.#start(item); }
        catch { this.#fail(); return { disposition: "pending", reason: LOST }; }
      }
      this.#queue.push(item);
      this.#bytes += bytes;
      this.#input({ input: id, state: "queued", policy: "follow_up", position: this.#queue.length });
      this.#queueChanged();
      return { disposition: "queued" };
    } catch (error) {
      if (error instanceof AcpJournalRefusal) {
        // A conflict does not change the original input with that ID; do not
        // publish a live rejection that could overwrite its current state.
        if (error.reason === "input_id_conflict") return refused(error.reason);
        if (["input_too_large", "invalid_input", "journal_full", "queue_full"].includes(error.reason)) {
          this.live.changed();
          return reject(error.reason);
        }
      }
      this.#fail();
      // A failed durable write may have committed. Do not suggest it is safe to
      // issue this operation again with a different command ID.
      return { disposition: "pending", reason: LOST };
    }
  }

  withdraw(id: string) {
    const index = this.#queue.findIndex(item => item.id === id);
    try {
      const item = this.#queue[index];
      if (item && this.journal.withdraw(id)) {
        this.#queue.splice(index, 1);
        this.#bytes -= item.bytes;
        this.#input({ input: id, state: "withdrawn" });
        this.#queueChanged();
        return { outcome: "withdrawn", item: id, text: item.text };
      }
      const turn = this.journal.receipt(id)?.turn;
      return turn === undefined ? { outcome: "unknown_item" } : { outcome: "already_started", turn };
    } catch {
      this.#fail();
      return { outcome: "unknown_item", reason: LOST };
    }
  }

  async startInitial(text: string): Promise<SubmitResult> {
    const id = this.initialId;
    if (!id || !this.#enabled || this.#turn !== 0 || this.session.state !== "idle" || this.journal.receipt(id)?.status !== "accepted") {
      return refused("ACP worker initial input is not available");
    }
    const ack = Promise.withResolvers<SubmitResult>();
    this.#initialAck = ack.resolve;
    try { this.#start({ id, text, bytes: Buffer.byteLength(text), images: [] }); }
    catch { this.#fail(); }
    return ack.promise;
  }

  #ackInitial(active: Active): void {
    if (active.id !== this.initialId || this.#initialAdmitted || !this.#enabled) return;
    try {
      this.journal.initialSent(active.id);
      this.#initialAdmitted = true;
      this.live.changed();
      this.#settleInitial({ disposition: "started", turn: active.turn });
    } catch { this.#fail(); }
  }

  #settleInitial(result: SubmitResult): void {
    const ack = this.#initialAck;
    this.#initialAck = undefined;
    ack?.(result);
  }

  #start(item: Queued): SubmitResult {
    const turn = this.#turn + 1;
    const entry = this.journal.begin(item.id, turn);
    const active = this.#active = {
      id: item.id, turn, tools: new Map<string, { name: string; status?: string }>(),
      activity: { phase: "working", since: entry.timestamp },
      open: { turn, message: 0, ended: true, message_at: entry.timestamp,
        journal: { message: 0, entry_id: entry.id }, text_offset: 0, text: "", thinking_offset: 0, thinking: "" },
    };
    this.#turn = turn;
    this.#lastError = undefined;
    this.live.events.emit("live_turn", { turn, state: "started", journal: active.open.journal });
    this.#input({ input: item.id, state: "started", turn });
    this.live.changed();
    this.#running = this.session.prompt(item.promptText ?? item.text,
      item.id === this.initialId ? () => this.#ackInitial(active) : undefined, item.images)
      .then(result => this.#finish(active, result), () => this.#finish(active, { kind: "lost", reason: "prompt_failed" }))
      .catch(() => this.#fail());
    return { disposition: "started", turn };
  }

  #finish(active: Active, result: AcpPromptResult): void {
    let persisted = false;
    try {
      // A valid agent turn result is itself evidence of delivery, even if it
      // was dispatched by the event loop before the pipe write callback.
      if (result.kind === "completed" || result.kind === "interrupted" && result.reason === "cancelled") this.#ackInitial(active);
      for (const step of this.journal.flush()) this.#step(active, step);
      const entry = this.journal.finish(result);
      this.#project(active, entry);
      persisted = true;
    } finally {
      this.#active = undefined;
      this.#lastError = !persisted || result.kind === "lost" || result.kind === "interrupted" && result.reason !== "cancelled"
        ? LOST : undefined;
      this.live.events.emit("live_turn", {
        turn: active.turn, state: "ended", aborted: !persisted || result.kind !== "completed",
        stop_reason: !persisted ? "journal_io" : result.kind === "completed" ? result.stopReason : result.reason,
        ...(this.#lastError ? { error: this.#lastError } : {}),
      });
      this.live.changed();
    }
    if (this.#lastError) {
      if (this.#enabled) this.fault();
      return;
    }
    if (!this.#enabled || !this.#queue.length) return;
    const next = this.#queue.shift()!;
    this.#bytes -= next.bytes;
    this.#queueChanged();
    this.#start(next);
  }

  update(update: AcpSessionUpdate): void {
    const active = this.#active;
    if (!this.#enabled || !active) return;
    try {
      const canAccept = this.journal.canAccept;
      for (const step of this.journal.update(update)) this.#step(active, step);
      if (canAccept !== this.journal.canAccept) this.live.changed();
      if (update.kind === "tool") {
        const call = this.journal.toolId(update.toolCallId);
        const tool = active.tools.get(call);
        const terminal = (status?: string) => status === "completed" || status === "failed";
        const output = update.content?.flatMap(item => item.text === undefined ? [] : [item.text]).join("\n");
        const moved = update.status !== undefined && tool?.status !== update.status;
        if (tool && !terminal(update.status) && !terminal(tool.status) && (moved || output)) {
          if (update.status) tool.status = update.status;
          this.live.events.emit("live_tool", { turn: active.turn, call, tool: tool.name, state: "updated",
            ...(tool.status ? { status: tool.status } : {}),
            ...(output ? { partial: utf8Tail(output, LIVE_TEXT_BYTES).text } : {}) });
        }
      }
    } catch { this.#fail(); }
  }

  #step(active: Active, step: AcpJournalStep): void {
    const { turn } = active;
    if (step.kind === "entry") return this.#project(active, step.entry);
    if (step.kind === "open") {
      active.open = { ...active.open, turn, message: step.message, ended: false, message_at: step.at,
        text_offset: 0, text: "", thinking_offset: 0, thinking: "" };
      return;
    }
    const kind = step.part === "text" ? "live_text" : "live_thinking";
    const bytes = Buffer.from(step.text, "utf8");
    let offset = step.offset;
    for (let start = 0; start < bytes.length;) {
      let end = Math.min(bytes.length, start + LIVE_TEXT_BYTES);
      while (end < bytes.length && ((bytes[end] ?? 0) & 0xc0) === 0x80) end--;
      this.live.events.emit(kind, { turn, message: step.message, offset, text: bytes.subarray(start, end).toString("utf8") });
      offset += end - start;
      start = end;
    }
  }

  #project(active: Active, entry: JournalEntry): void {
    const value = entry.message;
    const ordinal = value?.corralReply?.message;
    const { turn, tools } = active;
    if (value?.role === "assistant" && ordinal !== undefined) {
      // Streamed text and thinking already went out as deltas.
      for (const part of value.content ?? []) {
        if (part.type === "toolCall") {
          tools.set(part.id, { name: part.name });
          this.live.events.emit("live_tool", { turn, call: part.id, tool: part.name, state: "started", ...argumentsText(part.arguments) });
        }
      }
      const anchor = { message: ordinal, entry_id: entry.id };
      active.open = { ...active.open, message: ordinal, ended: true, message_at: entry.timestamp, journal: anchor,
        text: "", thinking: "", text_offset: 0, thinking_offset: 0 };
      this.live.events.emit("live_entry", { journal_turn: turn, journal: anchor });
    } else if (value?.role === "toolResult" && value.toolCallId && value.toolName) {
      const tool = tools.get(value.toolCallId);
      if (tool) tool.status = value.isError ? "failed" : "completed";
      this.live.events.emit("live_tool", { turn, call: value.toolCallId, tool: value.toolName, state: "ended", failed: value.isError === true });
      this.live.events.emit("live_entry");
    } else this.live.events.emit("live_entry");
  }

  async cancel(turn: number | undefined) {
    const active = this.#active;
    if (!this.#enabled || !active) return { cancelled: false, reason: "no open ACP turn" };
    if (turn !== undefined && turn !== active.turn) return { cancelled: false, reason: "stale ACP turn" };
    if (this.session.state !== "prompting") return { cancelled: false, reason: "ACP turn is no longer cancellable" };
    const sent = this.session.cancel();
    active.activity = { phase: "cancelling", since: new Date().toISOString() };
    this.live.changed();
    return await sent
      ? { cancelled: false, requested: true, reason: "cancellation requested; waiting for confirmation", turn: active.turn }
      : { cancelled: false, reason: "ACP cancellation could not be confirmed", turn: active.turn };
  }

  halt(): void {
    this.#enabled = false;
    this.#settleInitial({ disposition: "pending", reason: "delivery_unknown" });
    for (const item of this.#queue) this.#input({ input: item.id, state: "rejected", reason: "ACP host stopped before dispatch" });
    const changed = this.#queue.length > 0;
    this.#queue = [];
    this.#bytes = 0;
    if (changed) this.#queueChanged();
  }

  async settled() { await this.#running; }

  #fail(): void {
    this.#lastError = LOST;
    this.#settleInitial({ disposition: "pending", reason: "delivery_unknown" });
    this.fault();
  }
}
