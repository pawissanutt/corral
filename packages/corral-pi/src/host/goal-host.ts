import type { SubmitResult } from "../bridge/protocol.ts";
import type { GoalCommand, GoalCommandResult, GoalController, GoalInputTag } from "./goal.ts";

export type GoalBlock = {
  readonly reason: string;
  // Ordinary input gets the turn; only a real later settlement can reconsider it.
  readonly disposition: "priority" | "pause" | "wait";
  readonly recoverable?: boolean;
};

export type GoalStartStage = "admit" | "prepare" | "start";
export interface GoalStart {
  readonly tag: GoalInputTag;
  /** The SDK may await input/auth, then more startup hooks. The last call commits the attempt. */
  check(stage: GoalStartStage, block?: GoalBlock): string | undefined;
}

interface GoalFence {
  readonly branch: number;
  readonly owner: string;
  readonly tip: string | null;
}

interface GoalHostOptions {
  readonly controller: Pick<GoalController, "command" | "status" | "tag" | "canStart" | "start" | "beginTurn" | "settle" |
    "pause" | "wait" | "releaseWait" | "recover">;
  fence(): GoalFence;
  contains(entry: string): boolean;
  blocked(): GoalBlock | undefined;
  submit(start: GoalStart): Promise<SubmitResult>;
  changed(): void;
  defer?: (action: () => void) => void;
  id?: () => string;
}

type Outcome = "success" | "failed" | "cancelled";
type Reservation = { fence: GoalFence; arm?: string; revision?: number; cause: string; fromSettle: boolean };

const OWNER_PRIORITY: GoalBlock = { disposition: "priority",
  reason: "Earlier owner or session work has priority. If no turn follows, use /goal resume when idle." };

/** Owns only live admission and the Pi settlement episode. The controller owns all durable state. */
export class GoalHost {
  private pending: Reservation | undefined;
  private turn: string | undefined;
  private readonly id: () => string;

  constructor(private readonly options: GoalHostOptions) {
    this.id = options.id ?? (() => crypto.randomUUID());
  }

  command(command: GoalCommand, busy: boolean, blocked?: string): GoalCommandResult {
    const core = this.options.controller;
    const arming = command.action === "set" || command.action === "ready" || command.action === "resume";
    const result = core.command(command, arming ? { busy, blocked } : undefined);
    if (!result.ok || command.action === "status") return result;
    if (arming) this.schedule(this.id(), false);
    else this.pending = undefined;
    this.options.changed();
    return result;
  }

  beginTurn(tag?: GoalInputTag): void {
    // Pi can retry, compact and retry, or run more queued input before one final settlement.
    if (this.turn !== undefined) return;
    this.turn = this.id();
    this.options.controller.beginTurn(this.turn, tag);
  }

  settled(outcome: Outcome): void {
    const turn = this.turn;
    this.turn = undefined;
    if (turn === undefined) return;
    this.options.controller.settle(turn, outcome);
    if (outcome === "success") this.schedule(turn, true);
    else this.pending = undefined;
    this.options.changed();
  }

  pause(reason: string): void {
    this.pending = undefined;
    this.options.controller.pause(reason);
    this.options.changed();
  }

  recover(): void {
    this.pending = undefined;
    this.turn = undefined;
    this.options.controller.recover();
    this.options.changed();
  }

  private schedule(cause: string, fromSettle: boolean): void {
    const { state, armId: arm, revision } = this.options.controller.status();
    if (state !== "active" && !(fromSettle && state === "waiting")) return;
    const reservation = { fence: this.options.fence(), arm, revision, cause, fromSettle };
    this.pending = reservation;
    // Do not call prompt from within agent_settled: Pi would put it in its deferred list.
    // Give existing settled handlers and delivery microtasks the first opportunity to start.
    const defer = this.options.defer ?? setImmediate;
    defer(() => { void this.attempt(reservation); });
  }

  private validity(reservation: Reservation): "current" | "superseded" | "owner" {
    if (this.pending !== reservation) return "superseded";
    const { controller, fence, contains } = this.options;
    const now = fence(), status = controller.status();
    if (status.armId !== reservation.arm || status.revision !== reservation.revision || now.branch !== reservation.fence.branch
      || (reservation.fence.tip !== null && now.tip !== reservation.fence.tip && !contains(reservation.fence.tip))) return "superseded";
    return now.owner === reservation.fence.owner ? "current" : "owner";
  }

  private recordBlock(block: GoalBlock): void {
    const core = this.options.controller;
    if (block.disposition === "pause") core.pause(block.reason);
    else core.wait(block.reason, block.disposition === "priority" || block.recoverable);
    this.options.changed();
  }

  private async attempt(reservation: Reservation): Promise<void> {
    const { controller, blocked, submit, changed } = this.options;
    let vetoed = false;
    let consumed = false;
    try {
      const validity = this.validity(reservation);
      if (validity === "superseded") return;
      const block = blocked() ?? (validity === "owner" ? OWNER_PRIORITY : undefined);
      if (block) { this.recordBlock(block); return; }
      if (reservation.fromSettle) controller.releaseWait();
      const tag = controller.tag(reservation.cause);
      if (!tag) return;
      const result = await submit({ tag, check: (stage, block) => {
        if (consumed) return "Goal start was already committed";
        const validity = this.validity(reservation);
        if (validity === "superseded" || !controller.canStart(tag)) {
          vetoed = true;
          return "Goal start is no longer current";
        }
        const blocker = block ?? (validity === "owner" ? OWNER_PRIORITY : undefined);
        if (blocker) {
          vetoed = true;
          this.recordBlock(blocker);
          return blocker.reason;
        }
        if (stage !== "start") return;
        if (!controller.start(tag)) { vetoed = true; return "Goal start is no longer current"; }
        consumed = true;
        changed();
      } });
      if (result.disposition !== "started" && !vetoed) {
        const validity = this.validity(reservation);
        if (validity === "superseded") return;
        const block = blocked() ?? (validity === "owner" ? OWNER_PRIORITY : undefined);
        if (block && !consumed) this.recordBlock(block);
        else this.pause(`${consumed ? "Goal turn was not recorded" : "Could not start goal turn"}: ${result.reason ?? result.disposition}. Use /goal resume after checking the session.`);
      }
    } catch (error) {
      if (!vetoed && this.validity(reservation) !== "superseded") {
        this.pause(`Goal startup failed: ${error instanceof Error ? error.message : String(error)}. Use /goal resume after checking the session.`);
      }
    } finally {
      if (this.pending === reservation) this.pending = undefined;
    }
  }
}
