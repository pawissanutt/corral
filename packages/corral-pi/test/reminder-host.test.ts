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
  let startup = Promise.withResolvers<void>();
  let releaseStartup = Promise.withResolvers<void>();
  let competingPreflights = 0;
  const fx = await codeHost("worker", { enabled: [], extend: pi => {
    pi.on("input", async event => {
      if (event.text.startsWith("competing input ")) competingPreflights++;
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
      pause: () => owner.pause(), resume: () => owner.resume(), answer: input => owner.answer(input),
      queueState: limit => owner.queueState(limit),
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
      expect(typeof sampled.reminder_revision).toBe("number");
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
      const paused = await activity();
      expect(paused.reminder_epoch).toBeUndefined();
      expect(paused.reminder_revision).toBeUndefined();
      expect(await call("paused", "remind_worker", remind("paused"))).toMatchObject({ disposition: "rejected", reason: "paused" });
      await call("resume", "resume");
      const resumed = await activity();
      expect(resumed).toMatchObject({ turn: sampled.turn, reminder_epoch: sampled.reminder_epoch });
      expect(resumed.reminder_revision!).toBeGreaterThan(sampled.reminder_revision!);
      expect(await call("revision", "remind_worker", remind("revision", { revision: sampled.reminder_revision }))).toEqual({
        request_id: "revision", input: "board-reminder-revision", disposition: "rejected", reason: "stale_revision",
      });
      expect(await client.request(frame("invalid-revision", "remind_worker", remind("invalid-revision", { revision: "1" }))))
        .toMatchObject({ ok: false, error: { code: "bad_input" } });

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
      const fresh = await activity();
      expect(fresh.turn).toBe(sampled.turn);
      expect(fresh.reminder_revision!).toBeGreaterThan(resumed.reminder_revision!);
      expect(await call("accepted", "remind_worker", remind("accepted", { revision: fresh.reminder_revision }))).toMatchObject({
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

      const normalBusy = fx.holds.get("normal-busy");
      const normalTurn = fx.turn([
        { toolCalls: [{ callId: "hold-busy", name: "fixture_hold", arguments: { name: "normal-busy" } }] }, { text: "settled" },
      ]);
      void normalTurn.catch(() => {});
      try {
        await within(normalBusy.started, 2_000, "ordinary turn running");
        expect(await call("owner-busy", "submit_input", {
          text: "busy prompt", origin: "owner", busy_policy: "prompt",
        })).toMatchObject({ disposition: "rejected", reason: "busy" });
        expect(await call("busy-queue", "queue_state")).toMatchObject({ items: [] });
      } finally {
        normalBusy.release("continue");
        await normalTurn;
      }

      for (const [key, origin, policy] of [
        ["owner-steer", "owner", "steer"],
        ["owner-prompt", "owner", "prompt"],
        ["automatic-feedback", "auto", "steer"],
      ] as const) {
        startup = Promise.withResolvers<void>();
        releaseStartup = Promise.withResolvers<void>();
        competingPreflights = 0;
        const { turn } = await activity();
        const request = `startup-${key}`;
        const reminderId = `board-reminder-${request}`;
        const inputId = `board-${key}`;
        const text = `competing input ${key}`;
        const vetoed = nextEvent(events, ev => ev.kind === "input_settled" && ev.request_id === request, 2_000);
        void vetoed.catch(() => {});
        expect(await call(request, "remind_worker", remind(request, { text: "wait in startup", turn })))
          .toMatchObject({ disposition: "pending" });
        await within(startup.promise, 2_000, "reminder's SDK startup");
        // Pi reports streaming but this reminder can still be vetoed. Keep one
        // copy under the original input ID in the host queue, never in Pi's queue.
        expect(await within(call(key, "submit_input", {
          input_id: inputId, text, origin, busy_policy: policy,
        }), 1_000, `${key} during reminder startup`)).toMatchObject({
          request_id: key, input: inputId, disposition: "queued",
        });
        expect(await call("queue", "queue_state")).toMatchObject({
          items: [{ item: inputId, text, origin, mode: policy }],
        });
        expect(host.session.hasQueuedInput).toBeFalse();
        expect(competingPreflights).toBe(0);
        expect(await activity()).toMatchObject({ inputs: { [inputId]: { state: "pending" } } });
        fx.transport.script([{ text: "response" }]);
        const ended = nextEvent(events, ev => ev.kind === "turn_ended" && ev.turn === turn + 1, 2_000);
        void ended.catch(() => {});
        releaseStartup.resolve();
        expect(await vetoed).toMatchObject({ disposition: "rejected" });
        await ended;
        await host.drained();
        expect(host.session.hasQueuedInput).toBeFalse();
        expect(await call("drained-queue", "queue_state")).toMatchObject({ items: [] });
        expect(competingPreflights).toBe(1);
        expect(await activity()).toMatchObject({ inputs: {
          [reminderId]: { state: "failed" }, [inputId]: { state: "applied", turn: turn + 1 },
        } });
        const userMessages = host.session.sessionManager.getEntries().flatMap(entry => entry.type === "message"
          && entry.message.role === "user" && "corralInputId" in entry.message ? [entry.message] : []);
        expect(userMessages.filter(message => message.corralInputId === reminderId)).toEqual([]);
        const competing = userMessages.filter(message => message.corralInputId === inputId);
        expect(competing).toHaveLength(1);
        expect(competing[0]).toMatchObject({
          content: [{ type: "text", text }], corralRequestId: inputId, corralInput: { origin },
        });
      }

      const queued = nextEvent(events, ev => ev.kind === "input_settled" && ev.request_id === "startup-queue", 2_000);
      void queued.catch(() => {});
      expect(await call("startup-queue", "remind_worker", remind("startup-queue", {
        text: "queue during startup", turn: (await activity()).turn,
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

for (const source of ["socket", "pane"] as const) {
  test(`owner Pause and Answer do not wait for reminder startup with a parked ${source} follow-up`,
    () => assertFollowUpDuringReminder(source));
}

async function assertFollowUpDuringReminder(source: "socket" | "pane") {
  const startup = Promise.withResolvers<void>();
  const release = Promise.withResolvers<void>();
  let remote: RemoteOwner | undefined;
  const fx = await codeHost("worker", { enabled: [],
    paneInput: async (text, images, behavior) => await remote?.paneInput(text, images, behavior) ?? false,
    extend: pi => {
      pi.on("before_agent_start", async event => {
        if (event.messageType === "user" && event.prompt === "stalled reminder") {
          startup.resolve();
          await release.promise;
        }
      });
    },
  });
  const dir = mkdtempSync(join(tmpdir(), "corral-pi-reminder-"));
  try {
    const { host, events } = fx;
    const owner = remote = new RemoteOwner(host, events, new SessionRecord(dir, "R1", "worker", fx.cwd), host.session.sessionFile!, dir);
    const bridge = await startBridge({ path: join(dir, "host.sock"), sessionId: "R1", events, handlers: testHandlers({
      remindWorker: reminder => owner.remindWorker(reminder),
      submit: (input, request) => owner.submit(input, undefined, request),
      pause: () => owner.pause(), resume: () => owner.resume(), answer: input => owner.answer(input),
    }) });
    try {
      const client = await connect(bridge.path);
      const call = (id: string, command: string, args: Record<string, unknown> = {}) =>
        client.request({ version: 2, id, command, args });
      await fx.turn([{ text: "settled" }]);
      const { turn, reminder_epoch, reminder_revision } = owner.controlState().activity;
      expect(await call("reminder", "remind_worker", {
        turn, epoch: reminder_epoch, revision: reminder_revision,
        input_id: "board-reminder-stalled", text: "stalled reminder", expires_at_ms: Date.now() + 2_000,
      })).toMatchObject({ ok: true, result: { disposition: "pending" } });
      await within(startup.promise, 2_000, "reminder startup");
      if (source === "socket") {
        expect(await within(call("owner-follow-up", "submit_input", {
          text: "owner follow-up", origin: "owner", busy_policy: "follow_up",
        }), 1_000, "owner follow-up during reminder startup")).toMatchObject({ ok: true, result: {
          request_id: "owner-follow-up", input: "owner-follow-up", disposition: "queued",
        } });
      } else {
        expect(await within(host.session.followUp("owner follow-up"), 1_000, "pane follow-up during reminder startup"))
          .toBe("handled");
      }
      expect(host.session.hasQueuedInput).toBeFalse();
      expect(await within(call("pause", "pause"), 1_000, "pause while follow-up is parked"))
        .toMatchObject({ ok: true, result: { paused: true } });
      expect(await within(call("answer", "answer", { question: "missing", text: "owner answer" }),
        1_000, "answer while follow-up is parked")).toMatchObject({ ok: true, result: { status: "missing" } });
      const vetoed = nextEvent(events, ev => ev.kind === "input_settled" && ev.request_id === "reminder", 2_000);
      void vetoed.catch(() => {});
      release.resolve();
      expect(await vetoed).toMatchObject({ disposition: "rejected" });
      expect(owner.queueBrief().queue).toMatchObject([{
        ...(source === "socket" ? { key: "owner-follow-up" } : {}), policy: "follow_up", text: "owner follow-up",
      }]);
      fx.transport.script([{ text: "owner response" }]);
      const ended = nextEvent(events, ev => ev.kind === "turn_ended" && ev.turn === turn + 1, 2_000);
      void ended.catch(() => {});
      expect(await call("resume", "resume")).toMatchObject({ ok: true, result: { paused: false } });
      await ended;
      await host.drained();
      const messages = host.session.sessionManager.getEntries().flatMap(entry => entry.type === "message" && entry.message.role === "user"
        && Array.isArray(entry.message.content) && entry.message.content.some(part => part.type === "text" && part.text === "owner follow-up")
        ? [entry.message] : []);
      expect(messages).toHaveLength(1);
      expect(messages[0]).toMatchObject(source === "socket"
        ? { corralRequestId: "owner-follow-up", corralInput: { origin: "owner" } }
        : { corralInput: { origin: "pane" } });
    } finally { await bridge.close(); }
  } finally {
    release.resolve();
    await fx.close();
    rmSync(dir, { recursive: true, force: true });
  }
}
