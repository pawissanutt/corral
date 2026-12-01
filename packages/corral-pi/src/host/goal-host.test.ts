import { describe, expect, test } from "bun:test";
import type { SubmitResult } from "../bridge/protocol.ts";
import { GoalController, type GoalInputTag } from "./goal.ts";
import { GoalHost, type GoalBlock, type GoalStart, type GoalStartStage } from "./goal-host.ts";

function fixture() {
  const entries: { id: string; type: "custom"; customType: string; data: unknown }[] = [];
  const core = new GoalController({ entries: () => entries, append: (customType, data) => {
    entries.push({ id: `entry-${entries.length + 1}`, type: "custom", customType, data });
  } });
  const ready: (() => void)[] = [];
  const starts: GoalInputTag[] = [];
  const pending: GoalStart[] = [];
  const state = { branch: 0, owner: 0, block: undefined as GoalBlock | undefined, hold: false, submits: 0 };
  const releases: ((state: SubmitResult) => void)[] = [];
  const host = new GoalHost({ controller: core,
    fence: () => ({ branch: state.branch, owner: String(state.owner), tip: entries.at(-1)?.id ?? null }),
    contains: entry => entries.some(item => item.id === entry),
    blocked: () => state.block,
    changed: () => {}, defer: fn => { ready.push(fn); },
    submit: async start => {
      state.submits++;
      if (state.hold) {
        pending.push(start);
        return new Promise(resolve => { releases.push(resolve); });
      }
      for (const stage of ["admit", "prepare", "start"] as const) {
        const reason = start.check(stage, state.block);
        if (reason) return { disposition: "rejected", reason };
      }
      starts.push(start.tag);
      return { disposition: "started" };
    },
  });
  const advance = async () => { for (const fn of ready.splice(0)) fn(); await Promise.resolve(); };
  const set = (objective = "Preserve this exact objective") => host.command({ action: "set", objective }, false);
  const resume = () => host.command({ action: "resume" }, false);
  const check = (stage: GoalStartStage) => pending.at(-1)!.check(stage, state.block);
  const reject = (reason = "veto") => releases.shift()!({ disposition: "rejected", reason });
  return { host, core, entries, ready, starts, pending, state, advance, set, resume, check, reject };
}

const finish: GoalBlock = { disposition: "wait", reason: "The Finish offer has priority" };
const held: GoalBlock = { disposition: "priority", reason: "Held owner input has priority" };

describe("vetoable goal start", () => {
  test("owner admission wins before Pi preflight and its next successful settlement can resume work", async () => {
    const f = fixture();
    expect(f.set().ok).toBe(true);
    f.state.owner++;
    f.state.block = held;
    await f.advance();
    expect(f.state.submits).toBe(0);
    expect(f.core.status()).toMatchObject({ state: "waiting", attempts: 0, reason: held.reason });

    f.state.block = undefined;
    await f.advance();
    expect(f.starts).toHaveLength(0); // Clearing the queue alone is not a trigger.
    f.host.beginTurn();
    f.host.settled("success");
    await f.advance();
    expect(f.starts).toHaveLength(1);
    expect(f.core.status().attempts).toBe(1);
  });

  test("a pending idle pause vetoes a start after Pi's prepare step", async () => {
    const f = fixture();
    f.state.hold = true;
    f.set();
    await f.advance();
    expect(f.check("admit")).toBeUndefined();
    expect(f.check("prepare")).toBeUndefined();
    expect(f.core.status().attempts).toBe(0);
    f.state.owner++; // The pause transition has arrived but has not set the durable pause bit.
    expect(f.check("start")).toMatch(/priority/);
    expect(f.core.status().attempts).toBe(0);
    f.reject();
    f.host.pause("The owner paused this session");
    await f.advance();
    expect(f.core.status().state).toBe("paused");
    expect(f.state.submits).toBe(1);
  });

  test("a Finish offer appearing at the last boundary is not superseded, even when later withdrawn", async () => {
    const f = fixture();
    f.state.hold = true;
    f.set();
    await f.advance();
    expect(f.check("admit")).toBeUndefined();
    expect(f.check("prepare")).toBeUndefined();
    f.state.block = finish;
    expect(f.check("start")).toBe(finish.reason);
    f.reject();
    await f.advance();
    expect(f.core.status()).toMatchObject({ state: "waiting", attempts: 0, reason: finish.reason });
    expect(f.state.block).toBe(finish);
    f.state.block = undefined;
    await f.advance();
    expect(f.state.submits).toBe(1);
  });

  test("replacement makes an in-flight revision stale and sends only the new objective", async () => {
    const f = fixture();
    f.state.hold = true;
    f.set("Old objective");
    await f.advance();
    expect(f.check("admit")).toBeUndefined();
    f.set("New objective");
    expect(f.check("prepare")).toMatch(/no longer current/);
    f.reject();
    f.state.hold = false;
    await f.advance();
    expect(f.starts).toHaveLength(1);
    expect(f.starts[0]?.revision).toBe(2);
    expect(f.core.status()).toMatchObject({ objective: "New objective", attempts: 1 });
  });

  test("rewinding the transcript cancels the reservation and does not replay", async () => {
    const f = fixture();
    f.set();
    f.state.branch++;
    f.host.recover();
    await f.advance();
    expect(f.starts).toHaveLength(0);
    expect(f.core.status()).toMatchObject({ state: "paused", attempts: 0 });
    f.entries.splice(0);
    f.state.branch++;
    f.host.recover();
    expect(f.core.status().state).toBe("absent");
  });

  test("an attempt counts only at start and an uncertain launch is not resent", async () => {
    const f = fixture();
    f.state.hold = true;
    f.set();
    await f.advance();
    expect(f.check("admit")).toBeUndefined();
    expect(f.check("prepare")).toBeUndefined();
    expect(f.core.status().attempts).toBe(0);
    expect(f.check("start")).toBeUndefined();
    expect(f.check("start")).toMatch(/already committed/);
    expect(f.core.status().attempts).toBe(1);
    f.reject("lost transcript delivery");
    await f.advance();
    expect(f.state.submits).toBe(1);
    expect(f.core.status()).toMatchObject({ state: "paused", attempts: 1 });
    expect(f.core.status().reason).toContain("was not recorded");
  });
});

describe("goal settlement", () => {
  test("repeated low-level runs share one report token, and only final settlement schedules one turn", async () => {
    const f = fixture();
    f.set("Keep the original\nobjective wording");
    await f.advance();
    f.host.beginTurn(f.starts[0]);
    const note = f.core.note();
    expect(note).toMatch(/turn [0-9a-f-]+\./);
    expect(note).toContain("Keep the original\nobjective wording");
    f.host.beginTurn(); // Pi retries or continues after agent_end, no final settlement yet.
    expect(f.core.note()).toBe(note);
    await f.advance();
    expect(f.starts).toHaveLength(1);
    f.host.settled("success");
    f.host.settled("success");
    expect(f.ready).toHaveLength(1);
    await f.advance();
    expect(f.starts).toHaveLength(2);
    expect(f.starts[1]?.causalTurn).not.toBe(f.starts[0]?.causalTurn);
  });

  for (const outcome of ["cancelled", "failed"] as const) test(`${outcome} settlement pauses without retry`, async () => {
    const f = fixture();
    f.set();
    await f.advance();
    f.host.beginTurn(f.starts[0]);
    f.host.settled(outcome);
    await f.advance();
    expect(f.starts).toHaveLength(1);
    expect(f.core.status()).toMatchObject({ state: "paused", attempts: 1 });
    expect(f.core.status().reason).toContain(outcome);
  });
});
