import { EventLog } from "../bridge/events.ts";
import { clipText, type AcpObservation, type SessionState } from "../host/remote/state.ts";
import type { QueuedInput } from "../host/queue.ts";
import type { AcpPermissionReceipt } from "./permissions.ts";
import type { AcpNegotiatedSession, AcpSession } from "./session.ts";

export type AcpHostStatus = "starting" | "ready" | "stopping" | "lost";
interface StateFacts {
  status: AcpHostStatus;
  turn: number;
  activity?: SessionState["activity"];
  lastError?: string;
  queue: QueuedInput[];
  canQueue: boolean;
  storageFull: boolean;
  offeredCards: boolean;
  cards: SessionState["cards"];
  permissionReceipts: AcpPermissionReceipt[];
  configuring: boolean;
  optionIdle: boolean;
  waitingInitial: boolean;
  negotiated?: AcpNegotiatedSession;
  observations: AcpSession["observations"];
  attended: boolean;
  changesAvailable: boolean;
  textFiles: boolean;
  /** A task worker: replies stay text-only. */
  bound: boolean;
  promptImage: boolean;
}

/** A queued input can be edited back into the draft, which cannot restage its images. */
export const QUEUED_IMAGES = "ACP follow-ups are text only; send images when the turn ends";
export const USE_QUEUE = "ACP cannot steer an open turn; use Queue instead";

const unsupported = {
  steer: USE_QUEUE,
  rewind: "ACP rewind is not supported",
  children: "ACP delegated sessions are not available through this host",
  child_control: "ACP delegated sessions are not available through this host",
  plan_mode: "Corral Plan approval mode is not supported by the ACP host",
  compact: "ACP context compaction is not supported by this host",
  usage: "This ACP host does not report token counts or cost",
  model: "Use the negotiated ACP options instead of Pi model switching",
  pause: "ACP does not support pausing a session; cancel the turn or stop the host",
  relaunch: "ACP relaunch is not supported; keep this transcript or start a separate session",
} as const;

/** Match the v2 SessionState projection, not the Pi runtime or provider catalog. */
export function acpState(facts: StateFacts) {
  const { status, turn, activity, lastError, queue, negotiated } = facts;
  const open = activity !== undefined;
  const ready = status === "ready";
  const waiting = facts.waitingInitial ? "Waiting for the bound ACP worker's initial input" : undefined;
  const unavailable = status === "starting" ? "ACP session is starting"
    : status === "stopping" ? "ACP session is stopping" : "ACP session was lost";
  const cap = (id: string, reason?: string) => ({ id, ...(reason ? { unavailable: reason } : {}) });
  const counts = { live: 0, waiting: 0, total: 0 };
  const can = [
    cap("send", !ready ? unavailable : waiting ?? (facts.storageFull ? "The ACP session journal is full"
      : facts.configuring ? "An ACP option change is in progress"
      : open ? "An ACP turn is open; use Queue instead" : undefined)),
    cap("follow_up", !ready ? unavailable : waiting ?? (facts.storageFull ? "The ACP session journal is full"
      : facts.configuring ? "An ACP option change is in progress"
      : !facts.canQueue ? "The ACP follow-up queue is full" : undefined)),
    cap("cards", !ready ? unavailable : !facts.offeredCards ? "Unattended ACP permission requests are denied" : undefined),
    cap("acp_option", !ready ? unavailable : !negotiated?.settings.options.length ? "No ACP options were advertised"
      : !facts.optionIdle ? "ACP options can only be changed when idle" : undefined),
    cap("attachments", !ready ? unavailable : facts.bound ? "ACP task workers accept text only"
      : !facts.promptImage ? "This ACP agent does not accept image input"
      : facts.storageFull ? "The ACP session journal is full" : open ? QUEUED_IMAGES : undefined),
    cap("commands", !ready ? unavailable : waiting),
    cap("plan", !ready ? unavailable : waiting),
    cap("changes", !ready ? unavailable : !facts.attended ? "Checkout changes require an attended ACP session"
      : !facts.changesAvailable ? "No verified ACP checkout with a captured base is available" : undefined),
    cap("questions", !ready ? unavailable : !facts.attended ? "ACP questions require an attended session"
      : !negotiated?.question_form ? "ACP form questions were not negotiated" : undefined),
    cap("text_attachments", !ready ? unavailable : !facts.textFiles ? "Text file attachments require attended ACP Build or Code"
      : facts.storageFull ? "The ACP session journal is full" : facts.configuring ? "An ACP option change is in progress"
      : open ? "Send text files when the ACP turn ends" : undefined),
    cap("queue", ready ? undefined : unavailable),
    cap("cancel", !ready ? unavailable : !open ? "No ACP turn is open" : activity.phase === "cancelling" ? "Waiting for cancellation confirmation" : undefined),
    cap("stop", ready || status === "starting" ? undefined : unavailable),
    cap("resume", negotiated?.load_session ? "ACP resume requires a verified writer release and is not enabled"
      : negotiated ? "The ACP agent did not advertise session loading" : "ACP session loading was not negotiated"),
    ...Object.entries(unsupported).map(([id, reason]) => cap(id, reason)),
  ];
  // Legacy numeric fields are required on the wire. `reported: false` means none of
  // these counts is a measurement; no unknown cost is represented as a number.
  const usage = { reported: false as const, tokens: 0, context_tokens: 0, context_window: 0, cost_partial: true };
  const observation = acpObservation(facts.observations);
  return {
    mode: "headless", turn, open, paused: false, activity, last_error: lastError,
    usage, effort_levels: [], queue, queue_total: queue.length, cards: facts.cards, children: counts, jobs: counts, notices: [], can,
    ...(negotiated ? { acp: negotiated.settings } : {}),
    ...(observation ? { acp_observation: observation } : {}),
    ...(facts.permissionReceipts.length ? { acp_permission_receipts: facts.permissionReceipts } : {}),
  } satisfies SessionState & { usage: SessionState["usage"] & { reported: false };
    acp?: AcpNegotiatedSession["settings"]; acp_permission_receipts?: AcpPermissionReceipt[] };
}

function acpObservation({ title, usage }: AcpSession["observations"]): AcpObservation | undefined {
  const observation: AcpObservation = {};
  if (title && title.isWellFormed() && Buffer.byteLength(title) <= 512 && !/\p{Cc}/u.test(title)) observation.title = title;
  if (usage) {
    if (Number.isSafeInteger(usage.size) && usage.size > 0) {
      observation.context_size = usage.size;
      if (Number.isSafeInteger(usage.used) && usage.used >= 0) observation.context_used = usage.used;
    }
    if (usage.cost && Number.isFinite(usage.cost.amount) && usage.cost.amount >= 0 && /^[A-Za-z]{1,8}$/.test(usage.cost.currency)) {
      observation.cost_amount = usage.cost.amount;
      observation.cost_currency = usage.cost.currency;
    }
  }
  return Object.keys(observation).length ? observation : undefined;
}

export function queuePreview(key: string, text: string): QueuedInput {
  return { key, text: clipText(text, 200), bytes: Buffer.byteLength(text), policy: "follow_up", origin: "owner", actions: ["withdraw"] };
}

export interface AcpOpenTurn {
  readonly turn: number;
  readonly message: number;
  readonly ended: boolean;
  readonly message_at: string;
  readonly journal: { message: number; entry_id: string };
  readonly text_offset: number;
  readonly text: string;
  readonly thinking_offset: number;
  readonly thinking: string;
}

/** Ship bounded pages on the existing live ring; journal entries are the resync source. */
export class AcpLive {
  readonly events = new EventLog();
  #stateSeq = 0;
  #lastState?: string;

  constructor(readonly readState: () => ReturnType<typeof acpState>, readonly readOpen: () => AcpOpenTurn | undefined) {}

  changed(): void {
    const json = JSON.stringify(this.readState());
    if (json === this.#lastState) return;
    this.#lastState = json;
    this.#stateSeq = this.events.emit("live_state").seq;
  }

  partChanged(part: "commands" | "plan" | "changes"): void {
    this.events.emit("live_part", { part });
  }

  since(seq: number, maxBytes: number) {
    const initial = this.events.since(seq, 0, 1);
    const replace = seq === 0 || initial.gap !== undefined;
    const state = replace || seq < this.#stateSeq ? this.readState() : undefined;
    const open = replace ? this.readOpen() : undefined;
    const reserve = Buffer.byteLength(JSON.stringify({ state, open })) + 512;
    return { ...this.events.since(seq, maxBytes - reserve, 32), state, open };
  }
}
