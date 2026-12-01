import { describe, expect, test } from "bun:test";
import { BUILD_READY_GOAL, GOAL_ENTRY, GoalController, type GoalBranchEntry } from "./goal.ts";

function fixture() {
  let seq = 0;
  const branch: GoalBranchEntry[] = [];
  const append = (entry: GoalBranchEntry) => branch.push({ ...entry, id: `entry-${++seq}` });
  const host = { entries: () => branch, append: (customType: string, data: unknown) => append({ type: "custom", customType, data }),
    id: () => `goal-part-${++seq}` };
  const goal = new GoalController(host);
  function start(turn: string, ctl = goal) {
    const tag = ctl.tag(`cause-${turn}`)!;
    expect(tag).toBeDefined();
    expect(ctl.start(tag)).toBe(true);
    expect(ctl.start(tag)).toBe(false);
    ctl.beginTurn(turn, tag);
    return tag;
  }
  const toolResult = (toolName: string, text: string, isError = false) => append({ type: "message",
    message: { role: "toolResult", toolName, content: [{ type: "text", text }], isError } });
  const report = (turn: string, kind: "progress" | "blocked" | "claim_met", fields: { condition?: string; evidence?: string; tool?: string; revision?: number; goalId?: string } = {}) => {
    const { goalId, revision } = goal.status();
    return goal.reportTool().execute("call", { goalId, revision, turn, kind, condition: "Export regression",
      evidence: "Targeted check passed", ...fields }, undefined, undefined, undefined!);
  };
  return { goal, host, branch, append, start, toolResult, report };
}

const ready = { identity: "candidate+base+policy+gate+review", evidence: "Live Finish: configured gate and review passed" };

describe("session goal", () => {
  test("owner controls are branch records; stale tags cannot start a replacement or rearm", () => {
    const { goal, append, branch } = fixture();
    expect(goal.command({ action: "status" }).status.state).toBe("absent");
    expect(branch).toHaveLength(0);
    expect(goal.command({ action: "set", objective: "first" }, { busy: true }).ok).toBe(false);
    expect(goal.command({ action: "set", objective: "  \n" }).ok).toBe(false);
    const objective = "Reproduce the regression.\n  Keep wording and indentation. ";
    expect(goal.command({ action: "set", objective }).status.objective).toBe(objective);
    expect(goal.note()).toContain(objective);
    append({ type: "custom_message", customType: GOAL_ENTRY, data: { version: 1, revision: 10, action: "clear", goal: null } });
    append({ type: "custom", customType: GOAL_ENTRY, data: { version: 2, revision: 10, action: "clear", goal: null } });
    const initial = goal.status();
    const old = goal.tag("kickoff")!;
    expect(goal.command({ action: "resume" }).ok).toBe(false);
    goal.command({ action: "pause" });
    expect(goal.start(old)).toBe(false);
    expect(goal.command({ action: "resume" }, { blocked: "Waiting for permission" }).ok).toBe(false);
    expect(goal.command({ action: "resume" }).status.armId).not.toBe(initial.armId);
    expect(goal.start(old)).toBe(false);
    const replacement = goal.tag("settled")!;
    expect(goal.command({ action: "clear" }).status.state).toBe("absent");
    expect(goal.note()).toBeUndefined();
    const next = goal.command({ action: "set", objective: "ready" }).status;
    expect(next).toMatchObject({ revision: initial.revision! + 1, mode: "owner" });
    expect(next.goalId).not.toBe(initial.goalId);
    expect(goal.start(replacement)).toBe(false);
  });

  test("status and model notes reuse the projection until branch recovery", () => {
    const { host, branch, append } = fixture();
    let reads = 0;
    const goal = new GoalController({ ...host, entries: () => { reads++; return branch; } });
    expect(goal.status().state).toBe("absent");
    append({ type: "message", message: { role: "user", content: "ordinary chat" } });
    expect(goal.note()).toBeUndefined();
    expect(reads).toBe(1);
    goal.command({ action: "set", objective: "Reproduce the export crash" });
    append({ type: "compaction" });
    expect(goal.status().state).toBe("active");
    expect(goal.note()).toContain("Reproduce the export crash");
    expect(reads).toBe(1);
    branch.splice(1);
    goal.recover();
    expect(goal.status().state).toBe("absent");
    expect(reads).toBe(2);
  });

  test("hard limit counts admitted starts, survives reopening, and only explicit resume gives another arm", async () => {
    const { goal, host, start, toolResult, report } = fixture();
    goal.command({ action: "set", objective: "Resolve all export failures" });
    let tag;
    for (let i = 1; i <= 8; i++) {
      const turn = `turn-${i}`;
      tag = start(turn);
      toolResult("bash", `distinct successful check ${i}`);
      await report(turn, "progress", { tool: "bash", evidence: `Fixed export case ${i}` });
      goal.settle(turn, "success");
    }
    expect(goal.status()).toMatchObject({ state: "paused", attempts: 8, limit: 8, lifetimeAttempts: 8, noProgress: 0 });
    expect(goal.status().reason).toContain("limit");
    expect(goal.tag("ninth")).toBeUndefined();
    const reopened = new GoalController(host);
    reopened.recover();
    expect(reopened.status()).toEqual(goal.status());
    expect(reopened.command({ action: "resume" }).status).toMatchObject({ state: "active", attempts: 0, lifetimeAttempts: 8 });
    expect(reopened.start(tag!)).toBe(false);
    start("ninth", reopened);
    expect(reopened.status()).toMatchObject({ attempts: 1, lifetimeAttempts: 9 });
  });

  test("same successful result twice is no progress despite new invocation IDs and report wording", async () => {
    const { goal, start, toolResult, report } = fixture();
    goal.command({ action: "set", objective: "Verify exports" });
    for (let i = 0; i < 3; i++) {
      const turn = `turn-${i}`;
      start(turn);
      toolResult("bash", i === 1 ? "export\n  check #1 passed " : "export check #1 passed");
      await report(turn, "progress", { tool: "bash", evidence: `Reworded ${i}` });
      goal.settle(turn, "success");
    }
    expect(goal.status()).toMatchObject({ state: "paused", noProgress: 2, attempts: 3 });
    expect(goal.status().reason).toContain("No new relevant evidence");
  });

  for (const kind of ["unobserved", "failed", "todo"]) {
    test(`${kind} evidence cannot buy progress`, async () => {
      const { goal, start, toolResult, report } = fixture();
      goal.command({ action: "set", objective: "Targeted export check passes" });
      toolResult("bash", "A result from before the run");
      start("run");
      if (kind === "failed") toolResult("bash", "exit 1", true);
      if (kind === "todo") toolResult("todo", "revision 2 complete");
      await report("run", "progress", { tool: kind === "todo" ? "todo" : "bash", evidence: "Unverified evidence" });
      goal.settle("run", "success");
      expect(goal.note()).toContain("Unverified evidence");
      expect(goal.status().noProgress).toBe(1);
      start("unreported");
      goal.settle("unreported", "success");
      expect(goal.status()).toMatchObject({ state: "paused", noProgress: 2, attempts: 2 });
    });
  }

  for (const outcome of ["failed", "cancelled"] as const) {
    test(`a ${outcome} turn cannot leave a settled claim`, async () => {
      const { goal, start, report } = fixture();
      goal.command({ action: "set", objective: "Make the export UI clearer" });
      await expect(report("never-started", "claim_met")).rejects.toThrow();
      start("first");
      await expect(report("old-turn", "claim_met")).rejects.toThrow();
      await expect(report("first", "claim_met", { revision: 3 })).rejects.toThrow();
      await expect(report("first", "claim_met", { goalId: "another-goal" })).rejects.toThrow();
      await report("first", "claim_met");
      expect(goal.status().evidence).toBeUndefined();
      expect(goal.command({ action: "accept" }).ok).toBe(false);
      goal.settle("old-turn", "success");
      expect(goal.status().state).toBe("active");
      goal.settle("first", outcome);
      expect(goal.status()).toMatchObject({ state: "paused", attempts: 1 });
      expect(goal.command({ action: "accept" }).ok).toBe(false);
      goal.command({ action: "resume" });
      start("second");
      await expect(report("first", "claim_met")).rejects.toThrow();
      expect(goal.status().evidence).toBeUndefined();
    });
  }

  test("a settled prose claim waits for owner judgment, including prose identical to the ready objective", async () => {
    const { goal, start, report } = fixture();
    goal.command({ action: "set", objective: BUILD_READY_GOAL });
    start("turn");
    await report("turn", "claim_met");
    goal.settle("turn", "success");
    goal.observeBuildReady(ready);
    goal.releaseWait();
    expect(goal.status()).toMatchObject({ state: "waiting", mode: "owner", condition: "Export regression", evidence: "Targeted check passed" });
    expect(goal.status().reason).toContain("owner judgment");
    expect(goal.tag("continuation")).toBeUndefined();
    expect(goal.command({ action: "accept" }).status).toMatchObject({ state: "met", completion: "owner-accepted" });
  });

  test("ready mode only observes validated live readiness; invalidation does not rearm", async () => {
    const { goal, host, start, report, branch } = fixture();
    goal.command({ action: "ready" });
    start("run");
    await report("run", "claim_met");
    goal.settle("run", "success");
    expect(goal.status()).toMatchObject({ state: "active", mode: "build-ready", attempts: 1 });
    expect(goal.command({ action: "accept" }).ok).toBe(false);
    goal.wait("Finish offer pending", true);
    expect(goal.status().state).toBe("waiting");
    goal.observeBuildReady(ready);
    expect(goal.status()).toMatchObject({ state: "met", completion: "verified", attempts: 1, evidence: ready.evidence });
    const length = branch.length;
    goal.observeBuildReady(ready);
    expect(branch).toHaveLength(length);
    const reopened = new GoalController(host);
    reopened.recover();
    expect(reopened.status().state).toBe("paused");
    expect(reopened.status().evidence).not.toBe(ready.evidence);
    reopened.observeBuildReady(ready);
    reopened.observeBuildReady();
    expect(reopened.status()).toMatchObject({ state: "paused", attempts: 1 });
    expect(reopened.status().completion).toBeUndefined();
    expect(reopened.tag("stale")).toBeUndefined();
  });

  test("rewinding across a completion recovers only earlier branch evidence, disarmed", async () => {
    const { goal, branch, start, toolResult, report } = fixture();
    goal.command({ action: "set", objective: "Exports show the right fields" });
    start("progress");
    toolResult("bash", "one assertion fixed");
    await report("progress", "progress", { tool: "bash", evidence: "One assertion fixed" });
    goal.settle("progress", "success");
    const keep = branch.length;
    const old = start("claim");
    await report("claim", "claim_met", { evidence: "All assertions fixed" });
    goal.settle("claim", "success");
    goal.command({ action: "accept" });
    branch.splice(keep);
    goal.recover();
    expect(goal.status()).toMatchObject({ state: "paused", attempts: 1, evidence: "One assertion fixed" });
    expect(goal.start(old)).toBe(false);
    expect(goal.command({ action: "accept" }).ok).toBe(false);
    branch.splice(0);
    goal.recover();
    expect(goal.status().state).toBe("absent");
  });

  test("recovery drops a provisional claim even when the started turn remains on the branch", async () => {
    const { goal, start, report } = fixture();
    goal.command({ action: "set", objective: "Check exports" });
    start("interrupted");
    await report("interrupted", "claim_met");
    goal.recover();
    goal.settle("interrupted", "success");
    expect(goal.status()).toMatchObject({ state: "paused", attempts: 1 });
    expect(goal.command({ action: "accept" }).ok).toBe(false);
  });

  test("host can release only recoverable waits, without refreshing the allowance", async () => {
    const { goal, start, report } = fixture();
    goal.command({ action: "set", objective: "Collect the approved export data" });
    const { armId } = start("awaiting");
    goal.wait("Waiting for a child", true);
    expect(goal.tag("blocked")).toBeUndefined();
    goal.releaseWait();
    expect(goal.status()).toMatchObject({ state: "active", attempts: 1, armId });
    await report("awaiting", "blocked", { evidence: "The owner needs to open the archive" });
    goal.settle("awaiting", "success");
    goal.releaseWait();
    expect(goal.status()).toMatchObject({ state: "waiting", attempts: 1, armId });
    expect(goal.command({ action: "resume" }).status).toMatchObject({ state: "active", attempts: 0, lifetimeAttempts: 1 });
  });
});
