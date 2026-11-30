import { expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { startBridge } from "../src/bridge/server.ts";
import { RemoteOwner } from "../src/host/remote-owner.ts";
import { SessionRecord } from "../src/host/session-record.ts";
import { connect, testHandlers } from "./support/bridge-client.ts";
import { codeHost } from "./support/code-host.ts";
import { nextEvent, within } from "./support/wait.ts";

test("a worker reminder reserves immediately only at the sampled unoccupied turn", async () => {
  const preflight = Promise.withResolvers<void>();
  const release = Promise.withResolvers<void>();
  const startup = Promise.withResolvers<void>();
  const releaseStartup = Promise.withResolvers<void>();
  const fx = await codeHost("worker", { enabled: [], extend: pi => {
    pi.on("input", async event => {
      if (event.text === "competing preflight") { preflight.resolve(); await release.promise; }
    });
    pi.on("before_agent_start", async event => {
      if (event.messageType !== "user") return;
      if (event.prompt === "queue during startup") {
        pi.sendMessage({ customType: "fixture", content: "newer native input", display: true }, { deliverAs: "nextTurn" });
      } else if (event.prompt === "wait in startup") {
        startup.resolve();
        await releaseStartup.promise;
      }
    });
  } });
  const dir = mkdtempSync(join(tmpdir(), "corral-pi-reminder-"));
  try {
    const { host, events } = fx;
    const owner = new RemoteOwner(host, events, new SessionRecord(dir, "R1", "worker", fx.cwd), host.session.sessionFile!, dir);
    const bridge = await startBridge({ path: join(dir, "host.sock"), sessionId: "R1", events, handlers: testHandlers({
      state: () => owner.controlState(), remindWorker: reminder => owner.remindWorker(reminder),
      submit: (input, request) => owner.submit(input, undefined, request),
      pause: () => owner.pause(), resume: () => owner.resume(),
    }) });
    try {
      const client = await connect(bridge.path);
      const frame = (id: string, command: string, args: Record<string, unknown> = {}) => ({ version: 2, id, command, args });
      const call = async (id: string, command: string, args?: Record<string, unknown>) => {
        const reply = await client.request(frame(id, command, args));
        expect(reply.ok).toBeTrue();
        return reply.result;
      };
      const activity = async () => ((await call("state", "get_state")) as ReturnType<typeof owner.controlState>).activity;
      expect((await activity()).reminder_epoch).toBeUndefined();
      await fx.turn([{ text: "settled" }]);
      const sampled = await activity();
      expect(typeof sampled.reminder_epoch).toBe("string");
      const remind = (key: string, overrides: Record<string, unknown> = {}) => ({
        input_id: `board-reminder-${key}`, text: "Continue working", turn: sampled.turn, epoch: sampled.reminder_epoch,
        expires_at_ms: Date.now() + 1_000, ...overrides,
      });
      for (const [key, overrides, reason] of [
        ["turn", { turn: sampled.turn + 1 }, "turn_not_current"],
        ["epoch", { epoch: "old-host" }, "stale_epoch"],
        ["expired", { expires_at_ms: 0 }, "reminder_expired"],
      ] as const) {
        expect(await call(key, "remind_worker", remind(key, overrides))).toEqual({
          request_id: key, input: `board-reminder-${key}`, disposition: "rejected", reason,
        });
      }
      // Pause has been enqueued but not executed when the next frame in this write arrives.
      const replies = await client.batch([frame("pause", "pause"), frame("ordered", "remind_worker", remind("ordered"))]);
      expect(replies.find(reply => reply.id === "ordered")?.result).toMatchObject({ disposition: "rejected", reason: "busy" });
      expect((await activity()).reminder_epoch).toBeUndefined();
      expect(await call("paused", "remind_worker", remind("paused"))).toMatchObject({ disposition: "rejected", reason: "paused" });
      await call("resume", "resume");

      // Bypass tagged host input tracking: even an idle native queue must not be jumped.
      const residual = { role: "user" as const, content: "older input", timestamp: 0 };
      host.session.agent.followUp(residual);
      expect((await activity()).reminder_epoch).toBeUndefined();
      expect(await call("native", "remind_worker", remind("native"))).toMatchObject({ disposition: "rejected", reason: "busy" });
      expect(host.session.removeQueuedMessage(residual)).toBeTrue();
      expect((await activity()).inputs).toEqual({});

      const rejected = nextEvent(events, ev => ev.kind === "input_settled" && ev.request_id === "preflight", 2_000);
      void rejected.catch(() => {});
      expect(await call("preflight", "remind_worker", remind("preflight", { text: "competing preflight" }))).toMatchObject({
        request_id: "preflight", input: "board-reminder-preflight", disposition: "pending",
      });
      await within(preflight.promise, 2_000, "the reserved input's preflight");
      const reserved = await activity();
      expect(reserved).toMatchObject({ busy: true, inputs: { "board-reminder-preflight": { state: "pending" } } });
      expect(reserved.reminder_epoch).toBeUndefined();
      // A stalled background preflight must not hold the owner's pause order.
      // Even a pause followed by a resume vetoes the previously reserved input.
      expect(await within(call("later-pause", "pause"), 1_000, "pause during reminder preflight")).toMatchObject({ paused: true });
      await call("later-resume", "resume");
      release.resolve();
      expect(await rejected).toMatchObject({ disposition: "rejected" });

      fx.transport.script([{ text: "continued" }]);
      const started = nextEvent(events, ev => ev.kind === "input_settled" && ev.request_id === "accepted", 2_000);
      const ended = nextEvent(events, ev => ev.kind === "turn_ended" && ev.turn === sampled.turn + 1, 2_000);
      void started.catch(() => {});
      void ended.catch(() => {});
      expect(await call("accepted", "remind_worker", remind("accepted"))).toMatchObject({
        request_id: "accepted", input: "board-reminder-accepted", disposition: "pending",
      });
      expect(await started).toMatchObject({ disposition: "started", turn: sampled.turn + 1, origin: "auto", busy_policy: "prompt" });
      await ended;
      await host.drained();
      expect(await activity()).toMatchObject({ settled: true, reminder_epoch: sampled.reminder_epoch, inputs: {
        "board-reminder-preflight": { state: "failed" }, "board-reminder-accepted": { state: "applied", turn: sampled.turn + 1 },
      } });
      const recorded = host.session.sessionManager.getEntries().find(entry => entry.type === "message"
        && entry.message.role === "user" && "corralInputId" in entry.message && entry.message.corralInputId === "board-reminder-accepted");
      expect(recorded).toBeDefined();

      const vetoed = nextEvent(events, ev => ev.kind === "input_settled" && ev.request_id === "startup-steer", 2_000);
      void vetoed.catch(() => {});
      expect(await call("startup-steer", "remind_worker", remind("startup-steer", {
        text: "wait in startup", turn: sampled.turn + 1,
      }))).toMatchObject({ disposition: "pending" });
      await within(startup.promise, 2_000, "reminder's SDK startup");
      // Native Pi already considers this streaming, but its reminder can be
      // vetoed. Never acknowledge a steer into a queue with no turn to drain it.
      expect(await within(call("owner-steer", "submit_input", {
        text: "owner steer", origin: "owner", busy_policy: "steer",
      }), 1_000, "owner steer during reminder startup")).toMatchObject({ disposition: "rejected" });
      releaseStartup.resolve();
      expect(await vetoed).toMatchObject({ disposition: "rejected" });
      expect(host.session.hasQueuedInput).toBeFalse();

      const queued = nextEvent(events, ev => ev.kind === "input_settled" && ev.request_id === "startup-queue", 2_000);
      void queued.catch(() => {});
      expect(await call("startup-queue", "remind_worker", remind("startup-queue", {
        text: "queue during startup", turn: sampled.turn + 1,
      }))).toMatchObject({ disposition: "pending" });
      expect(await queued).toMatchObject({ disposition: "rejected" });
      expect(host.session.hasQueuedInput).toBeTrue();
    } finally { await bridge.close(); }
  } finally {
    release.resolve();
    releaseStartup.resolve();
    await fx.close();
    rmSync(dir, { recursive: true, force: true });
  }
});
