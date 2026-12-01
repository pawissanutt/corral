import type { ImageContent } from "@earendil-works/pi-ai";
import type { EventLog } from "../bridge/events.ts";
import { BridgeRefusal, type AnswerInput, type ReminderAdmission, type RewindInput, type SessionInput, type SubmitResult,
  type WorkerReminder } from "../bridge/protocol.ts";
import { isBoardInputId } from "./activity-inputs.ts";
import { loadOwnerAttachments } from "./owner-attachments.ts";
import type { PlanAnswer } from "./plan-mode.ts";
import type { HeldInput, SessionRecord } from "./session-record.ts";
import type { Withdrawal } from "./queue.ts";
import { rejectInput } from "./remote/input.ts";
import type { HostSession } from "./session.ts";

const DEFERRED_QUEUE_LIMIT = 64;
type DeferredInput = HeldInput & { readonly arrival: number; readonly reminder?: { images?: ImageContent[]; pane: boolean } };
type DeferredAdmission = { readonly key: string; readonly arrival: number };

/** One ordering point for pause and input admission; provider turns run outside it. */
export class RemoteOwner {
  private transitions: Promise<unknown> = Promise.resolve();
  private transitionCount = 0;
  private transitionEpoch = 0;
  private automationRetired = false;
  private flushing: HeldInput | undefined;
  // Manual compaction and vetoable reminder startup have no Pi run that can be
  // trusted to drain native input. Keep these in the host queue until Pi is idle.
  private readonly deferred: DeferredInput[] = [];
  private readonly consumed = new Map<string, SubmitResult>();
  private readonly admitting = new Set<string>();
  private arrival = 0;
  private drainingDeferred = false;
  private drainingItem: DeferredInput | undefined;
  private blockedItem: DeferredInput | undefined;
  private olderQueueNotice: DeferredInput | undefined;

  constructor(private readonly host: HostSession, private readonly events: EventLog, private readonly record: SessionRecord,
    private readonly sessionFile: string, private readonly runtimeDir: string) {
    for (const input of record.held) if (isBoardInputId(input.inputId)) host.activityInputs.admit(input.inputId);
    host.attachGoalOwner?.(() => ({ paused: this.paused, revision: `${this.transitionEpoch}:${this.arrival}`,
      inputPending: this.transitionCount > 0 || !this.reminderQueueClear || this.drainingDeferred }));
    // A shell action or pause can take readiness away between turns. Wake when the
    // host publishes its next state instead of polling while it owns that boundary.
    host.liveEvents.events.on(event => { if (event.kind === "live_state") this.wakeDeferredQueue(); });
  }

  private order<T>(operation: () => Promise<T>): Promise<T> {
    this.transitionEpoch++;
    this.transitionCount++;
    const result = this.transitions.then(operation).finally(() => { this.transitionCount--; });
    this.transitions = result.catch(() => undefined);
    return result;
  }

  get paused(): boolean { return this.record.paused; }

  private get reminderQueueClear(): boolean {
    return !this.automationRetired && !this.record.held.length && !this.deferred.length;
  }

  controlState() {
    return this.host.controlState(this.paused,
      this.transitionCount === 0 && this.reminderQueueClear ? this.transitionEpoch : undefined);
  }

  handoverWork(stopBusy: boolean): readonly string[] {
    return this.host.handoverWork(this.transitionCount > 0 || this.drainingDeferred, stopBusy);
  }

  /** Try the order now instead of queuing an admission beyond the engine's writer-lock window. */
  remindWorker(reminder: WorkerReminder): ReminderAdmission {
    const refused = this.host.workerReminderRefusal(reminder, this.paused);
    if (refused) return { disposition: "rejected", reason: refused };
    if (reminder.revision !== undefined && reminder.revision !== this.transitionEpoch) {
      return { disposition: "rejected", reason: "stale_revision" };
    }
    if (this.transitionCount || !this.reminderQueueClear) return { disposition: "rejected", reason: "busy" };
    if (Date.now() >= reminder.expiresAtMs) return { disposition: "rejected", reason: "reminder_expired" };
    const id = reminder.inputId;
    const duplicate = this.reserveReceipt(id);
    if (duplicate) return duplicate;
    // The receipt and SDK admission are reserved synchronously. Don't hold the
    // owner order across async SDK preflight; any newer transition supersedes it.
    const transitionEpoch = this.transitionEpoch;
    const settlement = this.finishTracked(id, async () => {
      const outcome = this.host.submitWorkerReminder(reminder, () => ({
        paused: this.paused, queueClear: transitionEpoch === this.transitionEpoch && this.reminderQueueClear,
      }));
      this.host.liveEvents.input({ input: id, state: "accepted" });
      const result = await outcome;
      if (result.disposition === "rejected") this.host.liveEvents.input(rejectInput(id, result.reason));
      return result;
    });
    return { settlement };
  }

  /**
   * Start an input now or not at all. It is ordered against pause like every admission, but a paused
   * session refuses it instead of parking it, and the order is held until its turn is open, so a pause that
   * follows cancels that turn rather than finding nothing to cancel.
   */
  start(input: SessionInput, answers?: PlanAnswer): Promise<SubmitResult> {
    return this.order(async () => this.paused ? { disposition: "rejected", reason: "paused" }
      : this.host.submitOpened(input, answers));
  }

  startAutomation(input: SessionInput, requestId: string, nonce: unknown): Promise<SubmitResult> {
    return this.order(async () => this.paused ? { disposition: "rejected", reason: "paused" }
      : this.host.submitAutomation(input, requestId, nonce));
  }

  retireAutomation(): Promise<{ retired: boolean; reason?: string }> {
    return this.order(async () => {
      if (this.automationRetired) return { retired: true };
      if (this.paused) return { retired: false, reason: "paused" };
      if (this.record.held.length || this.deferred.length) return { retired: false, reason: "busy" };
      const result = this.host.retireAutomation();
      this.automationRetired = result.retired;
      return result;
    });
  }

  submit(input: SessionInput, images?: ImageContent[], requestId?: string, pane = false): Promise<SubmitResult> {
    const inputId = input.inputId ?? requestId;
    const arrival = ++this.arrival;
    // Only tagged ordinary parent messages use compaction deferral; commands, child
    // inputs and owner answers keep their own admission paths.
    const compaction = input.inputId !== undefined && input.origin === "owner" && !pane && !images?.length
      && (input.to === undefined || input.to === "parent") && !input.text.trimStart().startsWith("/")
      ? { key: input.inputId, arrival } : undefined;
    // A reminder is lower priority than owner input and tagged board feedback.
    // The host uses this deferral only during vetoable reminder startup.
    const reminder = input.origin === "owner" || isBoardInputId(input.inputId)
      ? { key: inputId ?? `q-${crypto.randomUUID()}`, arrival } : undefined;
    const parkNow = compaction && this.host.liveEvents.compacting && !this.paused && !this.record.held.length
      && !this.host.pendingOwnerQuestions().length;
    const admit = () => this.track(input, async () => {
      if (this.automationRetired) return { disposition: "rejected", reason: "retired" };
      if (input.inputId !== undefined) {
        const consumed = this.consumed.get(input.inputId);
        if (consumed) return consumed;
        if (this.admitting.has(input.inputId)) return { disposition: "pending" };
      }
      if (inputId !== undefined && this.deferred.some(item => item.queueKey === inputId)) return { disposition: "queued" };
      if (inputId !== undefined && (this.host.queue.has(inputId) || this.record.held.some(item => item.queueKey === inputId))) {
        return { disposition: "rejected", reason: "input_already_queued" };
      }
      if (compaction) this.admitting.add(compaction.key);
      if (inputId !== undefined) this.host.liveEvents.input({ input: inputId, state: "accepted" });
      try {
        let result: SubmitResult;
        if (parkNow) {
          loadOwnerAttachments(this.runtimeDir, input.attachments, this.host.session.model);
          result = this.deferCompaction(input, compaction, requestId);
        } else {
          result = await this.admit(input, images, requestId, pane, compaction, reminder);
        }
        if (inputId !== undefined && result.disposition === "rejected") {
          this.host.liveEvents.input(rejectInput(inputId, result.reason));
        }
        return result;
      } catch (error) {
        if (inputId !== undefined) this.host.liveEvents.input(rejectInput(inputId,
          error instanceof BridgeRefusal ? error.reason : error instanceof Error ? error.message : undefined));
        throw error;
      } finally {
        if (compaction) this.admitting.delete(compaction.key);
      }
    });
    // A typed /compact or a prompt's own pre-run compaction may hold the transition.
    // Parking only appends; the eventual prompt start still waits on that transition.
    return parkNow ? admit() : this.order(admit);
  }

  private async track(input: SessionInput, submit: () => Promise<SubmitResult>): Promise<SubmitResult> {
    const id = input.inputId;
    return isBoardInputId(id) ? this.reserveReceipt(id) ?? this.finishTracked(id, submit) : submit();
  }

  private reserveReceipt(id: string): SubmitResult | undefined {
    const receipts = this.host.activityInputs;
    // The explicit ID names one submission, even across requests on different connections.
    switch (receipts.get(id)) {
      case "applied": return { disposition: "handled", reason: "input_already_applied" };
      case "pending": return { disposition: "pending", reason: "input_already_pending" };
      case "failed": return { disposition: "rejected", reason: "input_already_failed" };
    }
    // A legacy held queue or a frame ID can also occupy this key (neither proves application).
    if (this.host.queue.has(id) || this.record.held.some(item => item.queueKey === id)) {
      return { disposition: "rejected", reason: "input_already_queued" };
    }
    if (!receipts.admit(id)) return { disposition: "rejected", reason: "input_tracking_limit" };
  }

  private async finishTracked(id: string, submit: () => Promise<SubmitResult>): Promise<SubmitResult> {
    const receipts = this.host.activityInputs;
    try {
      const result = await submit();
      // A command/answer/child send can be handled without entering this agent's transcript.
      if (result.disposition === "rejected" || result.disposition === "handled") receipts.finish(id, "failed");
      return result;
    } catch (error) {
      receipts.finish(id, "failed");
      throw error;
    }
  }

  private async admit(input: SessionInput, images: ImageContent[] | undefined, requestId: string | undefined, pane: boolean,
    compaction: DeferredAdmission | undefined, reminder: DeferredAdmission | undefined): Promise<SubmitResult> {
    if (input.to !== undefined && input.to !== "parent") {
      if (input.attachments?.length || images?.length) return { disposition: "rejected", reason: "child_attachments_unsupported" };
      return await this.host.deliverRemoteChildInput(input.to, input.text)
        ? { disposition: "handled" } : { disposition: "rejected", reason: "child_not_steerable" };
    }
    const loaded = loadOwnerAttachments(this.runtimeDir, input.attachments, this.host.session.model);
    if (input.origin === "auto" && this.paused) {
      const key = input.inputId ?? requestId;
      const queueKey = key ?? `q-${crypto.randomUUID()}`;
      const position = this.host.queue.count(input.busyPolicy)
        + this.record.held.filter(item => item.busyPolicy === input.busyPolicy).length + 1;
      this.record.save(this.sessionFile, true, [...this.record.held, { ...input, queueKey, requestId }]);
      if (key !== undefined) this.host.liveEvents.input({ input: key, state: "queued", policy: input.busyPolicy, position });
      else this.host.liveEvents.stateChanged();
      return { disposition: "queued" };
    }
    const resumed = input.origin === "owner" && await this.flush();
    if (input.origin === "owner" && !input.attachments?.length && !images?.length &&
        await this.host.replyToQuestion(input.text)) return { disposition: "handled" };
    if (compaction) {
      const session = this.host.session;
      // Keep an explicit Send available to start a normal Pi turn when an older
      // native item is stranded; the app cannot withdraw read-only entries.
      const immediate = input.busyPolicy === "steer" && (session.isStreaming || session.agent.hasQueuedMessages());
      if (this.host.liveEvents.compacting || (this.deferred.length && !immediate)) {
        return this.deferCompaction(input, compaction, requestId);
      }
    }
    const result = await this.host.submitLocal(
      { ...input, text: input.text + loaded.text, busyPolicy: resumed && input.inputId === undefined ? "steer" : input.busyPolicy },
      images ?? (loaded.images.length ? loaded.images : undefined),
      { requestId, text: input.text, pane, ...(compaction ? { compaction: "defer" } : {}),
        deferReminder: reminder ? () => this.deferInput({ ...input, queueKey: reminder.key, requestId,
          arrival: reminder.arrival, reminder: { images, pane } }) : undefined },
    );
    // Pi may have run asynchronous preflight while a compaction began. This is a
    // pre-start refusal, never a retry of an input that Pi accepted or started.
    return compaction && result.disposition === "rejected" && result.reason === "compaction_in_progress"
      ? this.deferCompaction(input, compaction, requestId) : result;
  }

  private deferCompaction(input: SessionInput, { key, arrival }: DeferredAdmission, requestId: string | undefined): SubmitResult {
    return this.deferInput({ ...input, busyPolicy: "follow_up", queueKey: key, requestId, arrival });
  }

  private deferInput(input: DeferredInput): SubmitResult {
    if (!this.host.remoteActionsReady) return { disposition: "rejected", reason: "host_not_ready" };
    if (this.deferred.length >= DEFERRED_QUEUE_LIMIT) {
      return { disposition: "rejected", reason: `${input.reminder ? "Input" : "Compaction"} queue is full; edit or remove a queued message` };
    }
    // A prompt may have entered Pi preflight before a later message could park now.
    const later = this.deferred.findIndex(item => item.arrival > input.arrival);
    const index = later < 0 ? this.deferred.length : later;
    this.deferred.splice(index, 0, input);
    if (input.origin === "owner") this.host.noteDeferredInput(input.text);
    const policy = input.busyPolicy;
    this.host.liveEvents.input({ input: input.queueKey, state: "queued", policy,
      position: this.host.queue.count(policy) + this.deferred.slice(0, index).filter(item => item.busyPolicy === policy).length + 1 });
    this.wakeDeferredQueue();
    return { disposition: "queued" };
  }

  private wakeDeferredQueue(): void {
    const head = this.deferred[0];
    if (this.drainingDeferred || !head || head === this.blockedItem || this.paused || !this.host.remoteActionsReady) return;
    this.drainingDeferred = true;
    void this.drainDeferredQueue().finally(() => { this.drainingDeferred = false; });
  }

  private async drainDeferredQueue(): Promise<void> {
    while (this.deferred.length && !this.paused && this.host.remoteActionsReady) {
      const session = this.host.session;
      await session.waitForIdle();
      // The manual end event and auto settlement both run inside Pi's current action.
      await new Promise<void>(resolve => setImmediate(resolve));
      const keepGoing = await this.order(async () => {
        const item = this.deferred[0];
        if (!item || this.paused || !this.host.remoteActionsReady) return false;
        if (!this.host.session.isIdle) return true;
        // Pi normally consumes its own queue before going idle. Don't let a
        // compaction follow-up jump any survivors. A parked reminder competitor
        // is the original explicit Send, which can start a turn to drain them.
        if (!item.reminder && this.host.session.agent.hasQueuedMessages()) {
          if (this.olderQueueNotice !== item) {
            this.olderQueueNotice = item;
            this.host.liveEvents.note("warn", "Waiting behind earlier queued input. Send starts a new turn to resume that queue, or remove the earlier items if editable.", Date.now());
          }
          return false;
        }
        this.olderQueueNotice = undefined;
        this.drainingItem = item;
        try {
          const loaded = loadOwnerAttachments(this.runtimeDir, item.attachments, this.host.session.model);
          const delivered = Promise.withResolvers<boolean>();
          // This entry already owns a host queue slot. Start an idle turn or
          // wait again; don't also hand it to a native queue if a turn wins preflight.
          const result = await this.host.submitLocal({ ...item, text: item.text + loaded.text, busyPolicy: "prompt" },
            item.reminder?.images ?? (loaded.images.length ? loaded.images : undefined),
            { requestId: item.requestId, queueKey: item.queueKey, text: item.text, pane: item.reminder?.pane,
              compaction: "queued", delivered: delivered.resolve });
          if (result.disposition === "rejected" && (result.reason === "compaction_in_progress"
            || (result.reason === "busy" && !this.host.session.isIdle))) return true;
          if (result.disposition === "started" && !(await delivered.promise)) {
            throw new Error("Pi did not record the input in its transcript");
          }
          if (result.disposition !== "started" && result.disposition !== "handled" && result.disposition !== "queued") {
            throw new Error(result.reason ?? "Pi did not accept the queued input");
          }
          this.deferred.splice(this.deferred.indexOf(item), 1);
          if (result.disposition === "queued") {
            // A different, non-reminder run started during this request's preflight.
            // Pi now owns this exact steer/follow-up; don't leave a second copy here.
            this.host.liveEvents.stateChanged();
            return true;
          }
          this.consumed.set(item.queueKey, result);
          if (this.consumed.size > DEFERRED_QUEUE_LIMIT) {
            const oldest = this.consumed.keys().next().value;
            if (oldest !== undefined) this.consumed.delete(oldest);
          }
          if (result.disposition === "started" && result.turn !== undefined) {
            this.host.liveEvents.input({ input: item.queueKey, state: "started", turn: result.turn });
          } else if (result.disposition === "handled") {
            if (isBoardInputId(item.inputId)) this.host.activityInputs.finish(item.inputId, "failed");
            this.host.liveEvents.input({ input: item.queueKey, state: "withdrawn" });
            this.host.liveEvents.note("text", "Pi handled a queued input without adding it to the transcript", Date.now());
          }
          this.host.liveEvents.stateChanged();
          return true;
        } catch (error) {
          // Leave the head visible and recoverable rather than skipping it or retrying an
          // uncertain send. Withdraw/Edit removes it and releases the rest of the queue.
          this.blockedItem = item;
          const reason = error instanceof Error ? error.message : String(error);
          this.host.liveEvents.note("error", `Queued message held; edit or remove it: ${reason}`, Date.now());
          return false;
        } finally {
          this.drainingItem = undefined;
        }
      });
      if (!keepGoing) return;
    }
  }

  queueState(limit: number): Record<string, unknown> {
    return this.host.queue.snapshot(limit, [...this.deferred, ...this.record.held]);
  }

  queueBrief() {
    return this.host.queue.brief([...this.deferred, ...this.record.held]);
  }

  withdraw(key: string): Withdrawal {
    const queued = this.deferred.findIndex(item => item.queueKey === key && item !== this.drainingItem);
    if (queued >= 0) {
      const [item] = this.deferred.splice(queued, 1);
      if (item === this.blockedItem) this.blockedItem = undefined;
      if (isBoardInputId(key)) this.host.activityInputs.finish(key, "failed");
      this.host.liveEvents.input({ input: key, state: "withdrawn" });
      this.wakeDeferredQueue();
      return { outcome: "withdrawn", item: key, text: item!.text };
    }
    const started = this.consumed.get(key)?.turn;
    if (started !== undefined) return { outcome: "already_started", item: key, turn: started };
    const index = this.record.held.findIndex(item => item.queueKey === key && item !== this.flushing);
    if (index < 0) return this.host.queue.withdrawInput(key, true);
    const held = this.record.held.slice();
    const [item] = held.splice(index, 1);
    this.record.save(this.sessionFile, this.paused, held);
    if (item!.inputId !== undefined) this.host.activityInputs.finish(item!.inputId, "failed");
    if (item!.inputId !== undefined || item!.requestId !== undefined) this.host.liveEvents.input({ input: key, state: "withdrawn" });
    else this.host.liveEvents.stateChanged();
    return { outcome: "withdrawn", item: key, text: item!.text };
  }

  /** Reinject a genuine pane input if pause or reminder startup needs host admission. */
  async paneInput(text: string, images?: ImageContent[], streamingBehavior?: "steer" | "followUp"): Promise<boolean> {
    const reminder = this.host.workerReminderStarting || this.host.goalPromptPending;
    if (!this.paused && !this.record.held.length && !reminder) return false;
    const busyPolicy = reminder && streamingBehavior === "followUp" ? "follow_up" : "steer";
    const result = await this.submit({ text, origin: "owner", busyPolicy }, images, undefined, true);
    if (result.disposition === "rejected") throw new Error(result.reason ?? "owner input rejected");
    return true;
  }

  answer(input: AnswerInput): Promise<Record<string, unknown>> {
    return this.order(async () => ({ status: await this.host.answerQuestion(input, () => this.flush()) }));
  }

  pause(): Promise<Record<string, unknown>> {
    return this.order(async () => {
      if (!this.paused) {
        this.record.save(this.sessionFile, true);
        this.host.liveEvents.stateChanged();
        this.events.emit("paused");
      }
      return { ...(await this.host.cancel(undefined)), paused: true };
    });
  }

  rewind(input: RewindInput): Promise<Record<string, unknown>> {
    return this.order(() => this.host.rewind(input));
  }

  resume(): Promise<Record<string, unknown>> {
    return this.order(async () => {
      await this.flush();
      this.wakeDeferredQueue();
      return { paused: false };
    });
  }

  private async flush(): Promise<boolean> {
    if (!this.paused && !this.record.held.length) return false;
    // Retain undelivered input until Pi admits it; a rejection cannot silently drop the tail.
    while (this.record.held.length) {
      const input = this.flushing = this.record.held[0]!;
      try {
        // A stopped host can have persisted the input but not yet removed it from the held queue.
        if (input.inputId === undefined || this.host.activityInputs.get(input.inputId) !== "applied") {
          const loaded = loadOwnerAttachments(this.runtimeDir, input.attachments, this.host.session.model);
          const result = await this.host.submitLocal({ ...input, text: input.text + loaded.text,
            busyPolicy: input.inputId === undefined ? "steer" : input.busyPolicy },
            loaded.images.length ? loaded.images : undefined, { requestId: input.requestId, queueKey: input.queueKey, text: input.text });
          if (result.disposition === "rejected") {
            throw new BridgeRefusal("held_input_rejected", `${result.reason ?? "input rejected"}; fix the error and run corral reply or resume the session`);
          }
          if (input.inputId !== undefined && result.disposition === "handled") this.host.activityInputs.finish(input.inputId, "failed");
        }
        this.record.save(this.sessionFile, true, this.record.held.slice(1));
        this.host.liveEvents.stateChanged();
      } finally { this.flushing = undefined; }
    }
    this.record.save(this.sessionFile, false, []);
    this.host.liveEvents.stateChanged();
    this.events.emit("resumed");
    return true;
  }

  async setModel(args: Record<string, unknown>): Promise<Record<string, unknown>> {
    const { model, effort } = args;
    if (typeof model !== "string" || !model.trim() || model.length > 512 || (effort !== undefined && typeof effort !== "string")) {
      throw new BridgeRefusal("bad_input", "model and effort must be strings");
    }
    return this.order(async () => {
      await this.host.selectRemoteModel(model, effort);
      const selected = this.host.session.model;
      const selection = { model: selected ? `${selected.provider}/${selected.id}` : null, effort: this.host.session.thinkingLevel };
      this.events.emit("owner_model", selection);
      return selection;
    });
  }
}
