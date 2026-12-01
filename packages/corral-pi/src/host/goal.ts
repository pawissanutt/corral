// The active transcript branch is the only durable goal state. This controller does not schedule turns,
// inspect a worktree, or make Build readiness decisions.
import { createHash, randomUUID } from "node:crypto";
import { StringEnum } from "@earendil-works/pi-ai";
import type { ToolDefinition } from "@earendil-works/pi-coding-agent";
import { Type, type Static } from "typebox";
import { z } from "zod";

export const GOAL_ENTRY = "corral_goal";
export const GOAL_NOTE = "corral_goal_note";
export const GOAL_REPORT_TOOL = "goal_report";
export const BUILD_READY_GOAL = "Prepare the Build for my Finish decision: offer a candidate that passes the configured readiness checks. Do not land it.";
const TURN_LIMIT = 8;
const NO_PROGRESS_LIMIT = 2;
const TEXT_LIMIT = 512;
const OBJECTIVE_LIMIT = 8192;
const EVIDENCE_HISTORY = 32;
const Token = z.string().min(1).max(256);
const Text = z.string().min(1).max(TEXT_LIMIT);
const Mode = z.enum(["owner", "build-ready"]);
const ReportKind = ["progress", "blocked", "claim_met"] as const;
const Last = z.object({ kind: z.enum(ReportKind), condition: Text, evidence: Text });
const Ready = z.object({ identity: Text, evidence: Text });
const Goal = z.object({
  goalId: Token, revision: z.number().int().positive(), armId: Token,
  objective: z.string().min(1).max(OBJECTIVE_LIMIT), mode: Mode,
  state: z.enum(["active", "waiting", "paused", "met"]), reason: Text.optional(),
  wait: z.enum(["dependency", "blocked", "owner-judgment"]).optional(),
  last: Last.optional(), ready: Ready.optional(),
  completion: z.enum(["verified", "owner-accepted"]).optional(),
  starts: z.array(Token).max(TURN_LIMIT), lifetimeAttempts: z.number().int().nonnegative(),
  noProgress: z.number().int().min(0).max(NO_PROGRESS_LIMIT), seen: z.array(Token).max(EVIDENCE_HISTORY),
});
const Record = z.object({
  version: z.literal(1), revision: z.number().int().positive(),
  action: z.enum(["set", "ready", "resume", "pause", "clear", "accept", "start", "settle", "wait", "release", "recover", "observe"]),
  goal: Goal.nullable(),
});
type Goal = z.infer<typeof Goal>;
type GoalRecord = z.infer<typeof Record>;
export type GoalReadyObservation = z.infer<typeof Ready>;
type SimpleAction = "status" | "ready" | "resume" | "pause" | "clear" | "accept";
export type GoalCommand = { [Action in SimpleAction]: { action: Action } }[SimpleAction]
  | { action: "set"; objective: string };
export interface GoalInputTag {
  readonly goalId: string;
  readonly revision: number;
  readonly armId: string;
  readonly causalTurn: string;
}
export interface GoalStatus {
  readonly state: Goal["state"] | "absent";
  readonly goalId?: string;
  readonly revision?: number;
  readonly armId?: string;
  readonly objective?: string;
  readonly mode?: Goal["mode"];
  readonly reason?: string;
  readonly evidence?: string;
  readonly condition?: string;
  readonly completion?: Goal["completion"];
  readonly attempts: number;
  readonly limit: number;
  readonly lifetimeAttempts: number;
  readonly noProgress: number;
}
export interface GoalCommandResult { readonly ok: boolean; readonly status: GoalStatus; readonly message: string }
export interface GoalBranchEntry {
  readonly id?: string;
  readonly type?: string;
  readonly customType?: string;
  readonly data?: unknown;
  readonly message?: unknown;
}
export interface GoalHost {
  /** Root to leaf, including raw tool result messages (not the compacted model projection). */
  entries(): readonly GoalBranchEntry[];
  /** Append synchronously, including when the branch has no messages yet. */
  append(customType: string, data: unknown): void;
  id?(): string;
}

const ReportParams = Type.Object({
  goalId: Type.String({ minLength: 1, maxLength: 256, description: "The goal ID in the current goal note" }),
  revision: Type.Integer({ minimum: 1, description: "The revision in the current goal note" }),
  turn: Type.String({ minLength: 1, maxLength: 256, description: "The turn token in the current goal note" }),
  kind: StringEnum(ReportKind),
  condition: Type.String({ minLength: 1, maxLength: TEXT_LIMIT, description: "Which part of the objective this affects, and how" }),
  evidence: Type.String({ minLength: 1, maxLength: TEXT_LIMIT, description: "A concise observable result, artifact or blocker the owner can inspect" }),
  tool: Type.Optional(Type.String({ minLength: 1, maxLength: 128, description: "For progress: the exact tool name of the relevant successful result you saw this turn" })),
}, { additionalProperties: false });
type Report = Static<typeof ReportParams>;
const ReportInput = Last.extend({ goalId: Token, revision: z.number().int().positive(), turn: Token, tool: z.string().min(1).max(128).optional() });

function record(entries: readonly GoalBranchEntry[]): GoalRecord | undefined {
  for (let i = entries.length - 1; i >= 0; i--) {
    const entry = entries[i]!;
    if ((entry.type !== undefined && entry.type !== "custom") || entry.customType !== GOAL_ENTRY) continue;
    const parsed = Record.safeParse(entry.data);
    if (parsed.success && (parsed.data.goal === null || parsed.data.goal.revision === parsed.data.revision)) return parsed.data;
  }
  return undefined;
}

const sameGoal = (goal: Goal, tag: Pick<GoalInputTag, "goalId" | "revision" | "armId">): boolean =>
  goal.goalId === tag.goalId && goal.revision === tag.revision && goal.armId === tag.armId;
const reportable = (goal: Goal): boolean => goal.state === "active" || (goal.state === "waiting" && goal.wait === "dependency");
const short = (text: string): string => text.length > TEXT_LIMIT ? `${text.slice(0, TEXT_LIMIT - 1)}…` : text;
const recovered = "Recovered from the transcript; use /goal resume to continue.";
const paused = (goal: Goal, reason: string): Goal => ({ ...goal, state: "paused", wait: undefined, reason: short(reason) });

interface Running {
  readonly goalId: string;
  readonly revision: number;
  readonly armId: string;
  readonly turn: string;
  readonly after?: string;
  report?: { last: z.infer<typeof Last>; result?: string; at?: string };
}

function boundary(entries: readonly GoalBranchEntry[], run: Running): number | undefined {
  if (!run.after) return 0;
  const i = entries.findLastIndex(entry => entry.id === run.after);
  return i < 0 ? undefined : i + 1;
}

/** Match by tool name, not opaque IDs the model may never see. This is progress only, never a verifier. */
function progressResult(entries: readonly GoalBranchEntry[], from: number, tool: string | undefined): string | undefined {
  if (!tool || /(?:^|_)(?:todo|goal)(?:_|$)/i.test(tool)) return undefined;
  for (let i = entries.length - 1; i >= from; i--) {
    const entry = entries[i]!;
    if (entry.type !== "message") continue;
    const message = entry.message as { role?: unknown; toolName?: unknown; isError?: unknown; content?: unknown } | undefined;
    if (message?.role !== "toolResult" || message.toolName !== tool) continue;
    if (message.isError !== false || !Array.isArray(message.content) || !message.content.length) return undefined;
    const content = message.content.map(item => item?.type === "text" && typeof item.text === "string"
      ? { type: "text", text: item.text.replace(/\s+/g, " ").trim() } : item);
    if (content.every(item => item?.type === "text" && !item.text)) return undefined;
    // A new invocation ID or paraphrased report is not by itself new evidence.
    return createHash("sha256").update(JSON.stringify([tool, content])).digest("hex");
  }
  return undefined;
}

export function formatGoalStatus(status: GoalStatus): string {
  if (status.state === "absent") return "No goal set.";
  const completion = status.completion === "owner-accepted" ? " (owner-accepted)"
    : status.completion === "verified" ? " (verified)" : "";
  return [
    `Goal ${status.state}${completion} · ${status.attempts}/${status.limit} automatic turns (${status.lifetimeAttempts} lifetime)`,
    status.objective,
    status.reason,
    status.condition ? `Condition: ${status.condition}` : undefined,
    status.evidence ? `Evidence: ${status.evidence}` : undefined,
  ].filter(Boolean).join("\n");
}

export class GoalController {
  /** The transcript is authoritative; recover invalidates this projection on branch switches. */
  private cache: { current?: GoalRecord } | undefined;
  /** Not durable: a claim belongs to a live run and is discarded on cancellation, recovery or replacement. */
  private running: Running | undefined;

  constructor(private readonly host: GoalHost) {}

  private read(): GoalRecord | undefined { return (this.cache ??= { current: record(this.host.entries()) }).current; }
  private get goal(): Goal | undefined { return this.read()?.goal ?? undefined; }
  private id(): string { return this.host.id?.() ?? randomUUID(); }
  private write(action: GoalRecord["action"], goal: Goal | null, revision = goal?.revision ?? this.read()?.revision): void {
    if (revision === undefined) throw new Error("Cannot write a goal record without a revision");
    const current = { version: 1, revision, action, goal } satisfies GoalRecord;
    this.host.append(GOAL_ENTRY, current);
    this.cache = { current };
  }

  status(): GoalStatus { return this.toStatus(this.goal); }

  private toStatus(goal: Goal | undefined): GoalStatus {
    if (!goal) return { state: "absent", limit: TURN_LIMIT, attempts: 0, lifetimeAttempts: 0, noProgress: 0 };
    return { state: goal.state, goalId: goal.goalId, revision: goal.revision, armId: goal.armId,
      objective: goal.objective, mode: goal.mode, reason: goal.reason, condition: goal.ready ? undefined : goal.last?.condition,
      evidence: goal.ready?.evidence ?? goal.last?.evidence, completion: goal.completion,
      attempts: goal.starts.length, limit: TURN_LIMIT, lifetimeAttempts: goal.lifetimeAttempts, noProgress: goal.noProgress };
  }

  command(command: GoalCommand, context: { busy?: boolean; blocked?: string } = {}): GoalCommandResult {
    const result = (ok: boolean, message?: string): GoalCommandResult => {
      const status = this.status();
      return { ok, status, message: message ?? formatGoalStatus(status) };
    };
    if (command.action === "status") return result(true);
    const current = this.read(), goal = current?.goal;
    if (command.action === "set" || command.action === "ready") {
      if (context.busy) return result(false, "Stop the current turn or wait for it to finish before setting a goal.");
      const objective = command.action === "ready" ? BUILD_READY_GOAL : command.objective;
      if (!objective.trim() || objective.length > OBJECTIVE_LIMIT) return result(false, `Provide a nonempty objective of at most ${OBJECTIVE_LIMIT} characters.`);
      this.running = undefined;
      const next: Goal = { goalId: this.id(), revision: (current?.revision ?? 0) + 1, armId: this.id(), objective,
        mode: command.action === "ready" ? "build-ready" : "owner", state: "active", starts: [], lifetimeAttempts: 0,
        noProgress: 0, seen: [] };
      this.write(command.action, context.blocked ? paused(next, context.blocked) : next);
      return result(true);
    }
    if (!goal) return result(false, "No goal set.");
    switch (command.action) {
      case "pause":
        if (goal.state === "met") return result(false, "The goal is already met.");
        this.pause("Paused by the owner; use /goal resume to continue.");
        break;
      case "clear":
        this.running = undefined;
        this.write("clear", null, goal.revision);
        break;
      case "resume":
        if (goal.state === "active") return result(false, "The goal is already active; its allowance is unchanged.");
        if (goal.state === "met") return result(false, "The goal is already met.");
        if (context.busy || context.blocked) return result(false, context.blocked ?? "Stop the current turn or wait for it to finish before resuming the goal.");
        this.running = undefined;
        this.write("resume", { ...goal, armId: this.id(), state: "active", wait: undefined, reason: "Resumed by the owner.",
          starts: [], noProgress: 0, last: goal.last?.kind === "claim_met" ? undefined : goal.last });
        break;
      case "accept":
        if (goal.mode !== "owner" || goal.last?.kind !== "claim_met" || (goal.state !== "waiting" && goal.state !== "paused")) {
          return result(false, "There is no settled completion claim awaiting your judgment.");
        }
        this.running = undefined;
        this.write("accept", { ...goal, state: "met", wait: undefined, completion: "owner-accepted", reason: "Completion accepted by the owner." });
        break;
    }
    return result(true);
  }

  tag(causalTurn: string): GoalInputTag | undefined {
    const goal = this.goal;
    if (!goal) return undefined;
    const tag = { goalId: goal.goalId, revision: goal.revision, armId: goal.armId, causalTurn };
    return this.eligible(goal, tag) ? tag : undefined;
  }

  private eligible(goal: Goal, tag: GoalInputTag): boolean {
    return goal.state === "active" && sameGoal(goal, tag) && Token.safeParse(tag.causalTurn).success
      && goal.starts.length < TURN_LIMIT && !goal.starts.includes(tag.causalTurn);
  }

  canStart(tag: GoalInputTag): boolean {
    const goal = this.goal;
    return !!goal && this.eligible(goal, tag);
  }

  /** Only call at actual admission, after the host's final owner/queue/branch/Finish checks. */
  start(tag: GoalInputTag): boolean {
    const goal = this.goal;
    if (!goal || !this.eligible(goal, tag)) return false;
    this.write("start", { ...goal, starts: [...goal.starts, tag.causalTurn], lifetimeAttempts: goal.lifetimeAttempts + 1 });
    return true;
  }

  beginTurn(turn: string, tag?: GoalInputTag): void {
    if (this.running?.turn === turn) return;
    this.running = undefined;
    const goal = this.goal;
    if (!goal || !reportable(goal) || !Token.safeParse(turn).success) return;
    if (tag && (!sameGoal(goal, tag) || goal.starts.at(-1) !== tag.causalTurn)) return;
    this.running = { turn, goalId: goal.goalId, revision: goal.revision, armId: goal.armId, after: this.host.entries().at(-1)?.id };
  }

  settle(turn: string, outcome: "success" | "failed" | "cancelled"): void {
    const run = this.running;
    if (!run || run.turn !== turn) return;
    this.running = undefined;
    const goal = this.goal;
    if (!goal || !reportable(goal) || !sameGoal(goal, run)) return;
    const entries = this.host.entries();
    if (boundary(entries, run) === undefined) return;
    if (outcome !== "success") {
      this.write("settle", paused(goal, `The turn ${outcome}; use /goal resume after checking its effects.`));
      return;
    }
    const result = run.report;
    const settled = result && (!result.at || entries.some(entry => entry.id === result.at)) ? result : undefined;
    const last = settled?.last;
    let next: Goal = last ? { ...goal, last } : goal;
    if (last?.kind === "claim_met" && goal.mode === "owner") {
      this.write("settle", { ...next, state: "waiting", wait: "owner-judgment",
        reason: "Needs owner judgment; use /goal accept to accept this claim or /goal resume to continue." });
      return;
    }
    if (last?.kind === "blocked") {
      this.write("settle", { ...next, state: "waiting", wait: "blocked", reason: "Reported blocked; use /goal resume when the blocker is resolved." });
      return;
    }
    const digest = settled?.result;
    const progress = digest !== undefined && !goal.seen.includes(digest);
    next = { ...next, noProgress: progress ? 0 : Math.min(NO_PROGRESS_LIMIT, goal.noProgress + 1),
      seen: progress ? [...goal.seen, digest].slice(-EVIDENCE_HISTORY) : goal.seen };
    if (goal.starts.length >= TURN_LIMIT) next = paused(next, "Automatic turn limit reached; use /goal resume to continue.");
    else if (next.noProgress >= NO_PROGRESS_LIMIT) next = paused(next, "No new relevant evidence in two turns; use /goal resume to continue.");
    else if (next.state === "active") next = { ...next, reason: progress ? "New relevant tool result reported."
      : goal.mode === "build-ready" && last?.kind === "claim_met" ? "A claim is not a validated Finish offer."
      : "No new relevant evidence this turn." };
    this.write("settle", next);
  }

  pause(reason: string): void {
    this.running = undefined;
    const goal = this.goal;
    const why = reason.trim() || "Paused; use /goal resume to continue.";
    if (goal && goal.state !== "met" && (goal.state !== "paused" || goal.reason !== short(why))) this.write("pause", paused(goal, why));
  }

  wait(reason: string, recoverable = false): void {
    const goal = this.goal;
    if (!goal || !reportable(goal)) return;
    const wait = recoverable ? "dependency" : "blocked";
    const why = short(reason.trim() || "Waiting for a dependency.");
    if (goal.state === "waiting" && goal.wait === wait && goal.reason === why) return;
    this.write("wait", { ...goal, state: "waiting", wait, reason: why });
  }

  releaseWait(): void {
    const goal = this.goal;
    if (!goal || goal.state !== "waiting" || goal.wait !== "dependency") return;
    this.write("release", { ...goal, state: "active", wait: undefined, reason: "Dependency resolved." });
  }

  /** Call before exposing a newly loaded or switched branch. Nothing in a transcript proves a live offer or run. */
  recover(): void {
    this.running = undefined;
    this.cache = undefined;
    const goal = this.goal;
    if (!goal || goal.state === "paused" || goal.completion === "owner-accepted") return;
    this.write("recover", paused({ ...goal, ready: undefined, completion: undefined }, recovered));
  }

  /** `observation` comes only from Build's validated live offer, after checking its complete readiness identity. */
  observeBuildReady(observation?: GoalReadyObservation): void {
    const goal = this.goal;
    if (!goal || goal.mode !== "build-ready") return;
    const checked = observation && Ready.safeParse(observation);
    if (!checked || !checked.success) {
      if (goal.completion === "verified") this.write("observe", paused({ ...goal, ready: undefined, completion: undefined },
        "The verified Finish offer is no longer live; use /goal resume to continue."));
      return;
    }
    const ready = checked.data;
    if (goal.completion === "verified" && goal.ready?.identity === ready.identity && goal.ready.evidence === ready.evidence) return;
    this.running = undefined;
    this.write("observe", { ...goal, state: "met", wait: undefined, ready, completion: "verified", reason: "The live Finish offer is ready for your decision." });
  }

  note(): string | undefined {
    const goal = this.goal;
    if (!goal) return undefined;
    const status = this.toStatus(goal);
    const run = this.running;
    const canReport = run && sameGoal(goal, run) && reportable(goal);
    return [
      `Corral session goal ${status.goalId}, revision ${status.revision}${canReport ? `, turn ${run.turn}` : ""}.`,
      `Owner objective (verbatim):\n${status.objective}`,
      `State: ${status.state}. ${status.reason ?? "The objective has not been established yet."}`,
      `Automatic turns remaining in this arm: ${status.limit - status.attempts}.`,
      status.condition ? `Last affected or outstanding condition: ${status.condition}` : undefined,
      status.evidence ? `Last evidence: ${status.evidence}` : undefined,
      canReport ? "Use goal_report with these goalId, revision and turn values. Name the affected condition and observable evidence; for progress, name the tool whose result you saw in this turn. A report is provisional and cannot approve, land, or verify a Build."
        : "This note is not a new request to perform goal work or authority to act.",
    ].filter(Boolean).join("\n");
  }

  private report(input: unknown): void {
    const checked = ReportInput.safeParse(input);
    if (!checked.success) throw new Error("Provide the goal ID, revision, turn, affected condition and observable evidence.");
    const { goalId, revision, turn, kind, condition, evidence, tool } = checked.data;
    const run = this.running, goal = this.goal;
    if (!run || !goal || !reportable(goal) || !sameGoal(goal, run)
      || run.goalId !== goalId || run.revision !== revision || run.turn !== turn) throw new Error("This report does not match a live goal turn.");
    if (!condition.trim() || !evidence.trim()) throw new Error("Name the affected condition and observable evidence.");
    const entries = this.host.entries(), from = boundary(entries, run);
    if (from === undefined) throw new Error("This report does not match the active goal branch.");
    run.report = { last: { kind, condition: condition.trim(), evidence: evidence.trim() }, at: entries.at(-1)?.id,
      result: kind === "progress" ? progressResult(entries, from, tool) : undefined };
  }

  reportTool(): ToolDefinition {
    return {
      name: GOAL_REPORT_TOOL, label: "Report goal evidence", exposure: "model-only", executionMode: "sequential",
      description: "Report progress, a blocker, or a completion claim for the current Corral goal turn. This is provisional until successful settlement. It cannot change the objective, accept a claim, or verify Build readiness.",
      parameters: ReportParams,
      execute: async (_callId, params: Report) => {
        this.report(params);
        return { content: [{ type: "text", text: "Report recorded provisionally for this turn." }], details: { provisional: true } };
      },
    };
  }
}
