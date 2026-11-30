import { createHash, randomUUID } from "node:crypto";
import { BridgeRefusal } from "../bridge/protocol.ts";
import { optionId, type SessionCard } from "../host/remote/cards.ts";
import { jsonBytes, type CardBrief } from "../host/remote/state.ts";
import { ACP_QUESTION_MAX_ANSWER_BYTES, acpQuestionValue, type AcpQuestionLimits, type AcpQuestionOutcome, type AcpQuestionRequest } from "./session.ts";

export const ACP_QUESTION_PREFIX = "acp-question:";
export const ACP_QUESTION_TIMEOUT_MS = 120_000;
const MAX_HELD = 4;
const MAX_REQUESTS_PER_TURN = 128;
const MAX_EXPIRED = 256;
const MAX_DETAIL_BYTES = 12 * 1024;
// Leave room for the four permission cards in the same 48 KiB part, including framing.
const QUESTIONS_PART_ROOM = 14 * 1024;
const U32_MAX = 0xffff_ffff;
const TITLE = "ACP agent question";
const CANCEL = { action: "cancel" } as const;
const DECLINE = { action: "decline" } as const;

type Scope = { sessionId: string; turn: number };
type Clock = { now(): number; after(ms: number, task: () => void): () => void };
type Answer = { dismiss: true } | { option: string } | { text: string };
interface Held {
  card: SessionCard;
  detailBytes: number;
  scope: Scope;
  choices?: ReadonlyMap<string, string>;
  limits: AcpQuestionLimits;
  signal: AbortSignal;
  abort: () => void;
  deadline: number;
  cancelTimer: () => void;
  resolve: (outcome: AcpQuestionOutcome) => void;
}
const clock: Clock = {
  now: () => performance.now(),
  after(ms, task) {
    const timer = setTimeout(task, ms);
    timer.unref();
    return () => clearTimeout(timer);
  },
};
const record = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);
const nonempty = (value: unknown, max: number): value is string =>
  typeof value === "string" && value.isWellFormed() && value.length > 0 && Buffer.byteLength(value) <= max;
const nonblank = (value: unknown, max: number): value is string => nonempty(value, max) && value.trim().length > 0;
function invalid(reason: string): never { throw new BridgeRefusal("invalid_card_answer", reason); }

/** Shape validation independent of the held question (which may already have expired). */
export function parseAcpQuestionAnswer(answers: unknown, dismiss: unknown): Answer {
  if (dismiss === true && (answers === undefined || Array.isArray(answers) && answers.length === 0)) {
    return { dismiss: true };
  }
  if (dismiss !== false || !Array.isArray(answers) || answers.length !== 1) {
    invalid("Answer the one ACP question or decline it");
  }
  const answer: unknown = answers[0];
  if (!record(answer) || Object.keys(answer).some(key => key !== "options" && key !== "text")) {
    invalid("Expected one offered option or a text answer");
  }
  const { options = [], text } = answer;
  if (Array.isArray(options)) {
    if (options.length === 1 && text === undefined && nonblank(options[0], 84)) return { option: options[0] };
    if (options.length === 0 && nonempty(text, ACP_QUESTION_MAX_ANSWER_BYTES)) return { text };
  }
  return invalid("Expected one offered option or nonempty Unicode text of at most 1 KiB");
}

/** Ephemeral, one-shot questions scoped to the exact request, turn and host generation.
 * Neither answer values nor the provider's request IDs enter the journal. */
export class AcpQuestions {
  readonly #held = new Map<string, Held>();
  readonly #expired = new Set<string>();
  readonly #seen = new Set<string>();
  #seenTurn?: number;

  constructor(readonly port: {
    generation: string;
    attended: boolean;
    open(): Scope | undefined;
    changed(): void;
    clock?: Clock;
  }) {}

  #getClock() { return this.port.clock ?? clock; }

  briefs(): CardBrief[] {
    return [...this.#held.values()].map(({ card: { id, kind, title, expires_at } }) => ({ id, kind, title, expires_at }));
  }

  cards(after?: string): SessionCard[] {
    return [...this.#held.values()].map(({ card }) => card)
      .filter(card => after === undefined || `${card.opened_at}/${card.id}` > after);
  }

  async hold(request: AcpQuestionRequest, signal: AbortSignal): Promise<AcpQuestionOutcome> {
    if (!this.port.attended) return DECLINE;
    const scope = this.port.open();
    if (signal.aborted || scope?.sessionId !== request.sessionId) return CANCEL;
    if (!(typeof request.requestId === "string" || Number.isSafeInteger(request.requestId))) return DECLINE;
    if (this.#seenTurn !== scope.turn) { this.#seenTurn = scope.turn; this.#seen.clear(); }
    const key = createHash("sha256").update(JSON.stringify([scope.sessionId, request.requestId])).digest("hex");
    if (this.#seen.has(key) || this.#seen.size >= MAX_REQUESTS_PER_TURN) return DECLINE;
    this.#seen.add(key);
    if (this.#held.size >= MAX_HELD) return DECLINE;

    const { field, message } = request;
    if (!nonblank(message, 1024) || !Number.isSafeInteger(field.maxBytes) || field.maxBytes < 1) return DECLINE;
    const { minChars, maxChars, choices, choiceTitles } = field;
    const maxBytes = Math.min(ACP_QUESTION_MAX_ANSWER_BYTES, field.maxBytes);
    if ((minChars !== undefined && (!Number.isSafeInteger(minChars) || minChars < 0)) ||
        (maxChars !== undefined && (!Number.isSafeInteger(maxChars) || maxChars < 1)) ||
        (minChars ?? 1) > Math.min(maxBytes, maxChars ?? Infinity)) return DECLINE;
    const limits = { minChars, maxChars, maxBytes };
    if (choices && (!choices.length || choices.length > 8 || new Set(choices).size !== choices.length ||
        choices.some(value => !acpQuestionValue(value, limits) || !value.trim()))) return DECLINE;
    if (choiceTitles && (choiceTitles.length !== choices?.length || choiceTitles.some(label => !nonblank(label, 512)))) return DECLINE;
    const options = (choices ?? []).map((value, index) => ({ id: optionId(value, index), label: choiceTitles?.[index] ?? value, destructive: false }));
    const id = `${ACP_QUESTION_PREFIX}${this.port.generation}:${randomUUID()}`;
    const stamp = Date.now();
    const card: SessionCard = { id, kind: "question", title: TITLE, opened_at: new Date(stamp).toISOString(),
      expires_at: new Date(stamp + ACP_QUESTION_TIMEOUT_MS).toISOString(), body_more: false,
      questions: [{ header: field.title, text: field.description ? `${message}\n\n${field.description}` : message,
        options, free_text: choices === undefined, multi: false,
        ...(choices === undefined && minChars !== undefined ? { min_chars: minChars } : {}),
        // The card uses u32 bounds; values above u32 cannot bind within the byte budget.
        ...(choices === undefined && maxChars !== undefined ? { max_chars: Math.min(maxChars, U32_MAX) } : {}),
      }] };
    const detailBytes = jsonBytes(card) + 1;
    if (detailBytes > MAX_DETAIL_BYTES || detailBytes + [...this.#held.values()]
      .reduce((sum, item) => sum + item.detailBytes, 0) > QUESTIONS_PART_ROOM) return DECLINE;

    const { promise, resolve } = Promise.withResolvers<AcpQuestionOutcome>();
    const time = this.#getClock();
    const deadline = time.now() + ACP_QUESTION_TIMEOUT_MS;
    const abort = () => this.#release(id, CANCEL);
    const cancelTimer = time.after(Math.ceil(Math.max(0, deadline - time.now())), abort);
    this.#held.set(id, { card, detailBytes, scope, choices: choices && new Map(choices.map((choice, index) => [options[index]!.id, choice])),
      limits, signal, abort, deadline, cancelTimer, resolve });
    signal.addEventListener("abort", abort, { once: true });
    this.port.changed();
    return promise;
  }

  answer(id: string, answer: Answer): { status: "answered" | "dismissed" | "missing" | "expired" } {
    const held = this.#held.get(id);
    if (!held) return { status: this.#expired.has(id) ? "expired" : "missing" };
    const scope = this.port.open();
    if (held.signal.aborted || this.#getClock().now() >= held.deadline ||
        scope?.sessionId !== held.scope.sessionId || scope.turn !== held.scope.turn) {
      this.#release(id, CANCEL);
      return { status: "expired" };
    }
    if ("dismiss" in answer) {
      this.#release(id, DECLINE);
      return { status: "dismissed" };
    }
    const value = "option" in answer ? held.choices?.get(answer.option)
      : held.choices === undefined && acpQuestionValue(answer.text, held.limits) ? answer.text : undefined;
    if (value === undefined) invalid("Choose an offered option or provide text within the question's limit");
    this.#release(id, { action: "accept", value });
    return { status: "answered" };
  }

  close(): void { for (const id of this.#held.keys()) this.#release(id, CANCEL); }

  #release(id: string, outcome: AcpQuestionOutcome): void {
    const held = this.#held.get(id);
    if (!held) return;
    this.#held.delete(id);
    held.cancelTimer();
    held.signal.removeEventListener("abort", held.abort);
    if (outcome.action === "cancel") {
      this.#expired.add(id);
      if (this.#expired.size > MAX_EXPIRED) this.#expired.delete(this.#expired.values().next().value!);
    }
    held.resolve(outcome);
    this.port.changed();
  }
}
