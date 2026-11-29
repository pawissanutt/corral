import { expect, test } from "bun:test";
import { dirname, join } from "node:path";
import { startBridge } from "../src/bridge/server.ts";
import { RemoteOwner } from "../src/host/remote-owner.ts";
import { installRemote } from "../src/host/remote/index.ts";
import { SessionRecord } from "../src/host/session-record.ts";
import { connect, testHandlers } from "./support/bridge-client.ts";
import { codeHost } from "./support/code-host.ts";
import { nextEvent } from "./support/wait.ts";

for (const mode of ["manual", "automatic after run", "interrupted typed", "automatic before run"] as const) {
  test(`owner input waits for ${mode} Pi compaction and drains in order once`, async () => {
    const compact = Promise.withResolvers<string>();
    const compacting = Promise.withResolvers<string>();
    const inputPreflight = Promise.withResolvers<void>();
    const releaseInput = Promise.withResolvers<void>();
    const fx = await codeHost("assistant", { catalog: 10, extend(pi) {
      pi.on("input", async event => {
        if (mode === "manual" && event.text === "First after compaction") {
          inputPreflight.resolve();
          await releaseInput.promise;
        }
        return { action: "continue" };
      });
      pi.on("session_before_compact", async event => {
        compacting.resolve(event.reason);
        const summary = await compact.promise;
        return { compaction: { summary, firstKeptEntryId: event.preparation.firstKeptEntryId,
          tokensBefore: event.preparation.tokensBefore } };
      });
    } });
    const { host, events } = fx;
    const session = host.session;
    const file = session.sessionFile!;
    const dir = join(dirname(file), "bridge");
    const owner = new RemoteOwner(host, events, new SessionRecord(dir, "A-compact", "assistant", fx.cwd), file, dir);
    installRemote(host, owner, dir);
    const bridge = await startBridge({ path: join(dir, "compact.sock"), events, sessionId: "A-compact" });
    bridge.attach(testHandlers({ submit: (input, request) => owner.submit(input, undefined, request),
      queueState: limit => owner.queueState(limit) }), host.liveEvents, host.remoteRegistry);
    const call = async (command: string, args: Record<string, unknown> = {}) => {
      const client = await connect(bridge.path);
      try { return await client.request({ version: 2, id: command, command, args }); }
      finally { client.close(); }
    };
    try {
      session.settingsManager.applyOverrides({ compaction: { enabled: false, keepRecentTokens: 1 } });
      const preRun = mode === "automatic before run";
      const input = session.model!.contextWindow - 10_000;
      await fx.turn([{ text: "a retained reply", ...(preRun ? { usage: { input, output: 3 } } : {}) }],
        "an earlier prompt to condense");
      let older: string | undefined;
      const submit = (input_id: string, text: string, busy_policy: "follow_up" | "steer") =>
        call("submit_input", { input_id, text, busy_policy, origin: "owner" });
      let first: ReturnType<typeof submit> | undefined;
      let work: Promise<unknown>;
      if (mode === "manual") {
        first = submit("first", "First after compaction", "steer");
        void first.catch(() => {});
        await inputPreflight.promise;
        work = call("compact");
      } else if (mode === "interrupted typed") {
        // A cancelled prior turn can leave its Pi follow-up queue behind.
        await session.followUp("Older follow-up");
        older = host.queue.items()[0]!.key;
        work = submit("compact", "/compact", "steer");
      } else {
        session.settingsManager.applyOverrides({ compaction: { enabled: true, keepRecentTokens: 1, reserveTokens: 100_000 } });
        work = preRun ? submit("kickoff", "Start a fresh turn", "steer")
          : fx.turn([{ text: "trigger the threshold", usage: { input, output: 3 } }], "threshold input");
      }
      void work.catch(() => {});
      expect(await compacting.promise).toBe(mode.startsWith("automatic") ? "threshold" : "manual");
      if (preRun) expect(await work).toMatchObject({ ok: true, result: { disposition: "pending" } });
      expect(host.remoteState(owner).state.activity?.phase).toBe("compacting");
      // Manual: this prompt already entered Pi's preflight; automatic: a stale app
      // still sends Steer while the summary is running. Neither request can start now.
      const queueSecond = async () => expect(await submit("second", "Second after compaction", "follow_up"))
        .toMatchObject({ ok: true, result: { disposition: "queued" } });
      if (mode === "manual") await queueSecond();
      releaseInput.resolve();
      expect(await (first ?? submit("first", "First after compaction", "steer")))
        .toMatchObject({ ok: true, result: { disposition: "queued" } });
      if (mode !== "manual") await queueSecond();
      if (mode === "interrupted typed") {
        expect(await submit("first", "First after compaction", "steer"))
          .toMatchObject({ ok: true, result: { disposition: "queued" } });
      }
      if (mode === "manual") {
        const refused = await call("submit_input", { input_id: "refused", text: "Missing upload", origin: "owner",
          busy_policy: "follow_up", attachments: [{ id: "a1", kind: "file", name: "missing.txt", bytes: 1, sha256: "a".repeat(64) }] });
        expect(refused).toMatchObject({ ok: false, error: { code: "bad_attachment" } });
      }
      expect(await call("queue_state")).toMatchObject({ ok: true, result: { items: [
        ...(older ? [{ item: older, text: "Older follow-up", mode: "follow_up" }] : []),
        { item: "first", text: "First after compaction", mode: "follow_up" },
        { item: "second", text: "Second after compaction", mode: "follow_up" },
      ] } });
      const live = await call("live_since", { seq: 0 });
      expect(live.ok).toBeTrue();
      const events = live.result?.events as { kind: string; input?: string; state?: string }[];
      expect(events.filter(event => event.kind === "live_input" && event.state === "started")).toEqual([]);
      expect(events.filter(event => event.kind === "live_input" && event.state === "queued").map(event => event.input))
        .toEqual(mode === "manual" ? ["second", "first"] : ["first", "second"]);

      const delivered = Promise.withResolvers<void>();
      const unsubscribe = session.subscribe(event => {
        if (event.type !== "agent_settled") return;
        const keys = session.sessionManager.getEntries().flatMap(entry => entry.type === "message"
          && entry.message.role === "user" && "corralRequestId" in entry.message ? [entry.message.corralRequestId] : []);
        if (keys.includes("second")) delivered.resolve();
      });
      try {
        fx.transport.script([
          ...(preRun ? [{ text: "kickoff answer" }] : []),
          ...(older ? [{ text: "wake answer" }, { text: "older input answered" }] : []),
          { text: "first answer" }, { text: "second answer" },
        ]);
        const held = older ? nextEvent(host.liveEvents.events, event => event.kind === "live_state"
          && host.liveEvents.notices.some(note => note.text.includes("earlier queued input"))) : undefined;
        if (mode === "interrupted typed") session.abortCompaction();
        compact.resolve("condensed fixture history");
        const outcome = await work;
        if (mode === "manual") expect(outcome).toMatchObject({ ok: true });
        if (older) {
          expect(outcome).toMatchObject({ ok: true, result: { disposition: "rejected" } });
          await held;
          expect(await call("queue_state")).toMatchObject({ ok: true, result: {
            items: [{ item: older }, { item: "first" }, { item: "second" }],
          } });
          // The older item belongs to the pane, so the app can't edit it. An explicit idle
          // Send starts a Pi turn that consumes it, without moving a queued item past it.
          expect(await submit("wake", "Resume the conversation", "steer"))
            .toMatchObject({ ok: true, result: { disposition: "started" } });
        }
        await delivered.promise;
      } finally { unsubscribe(); }
      const messages = session.sessionManager.getEntries().flatMap(entry => entry.type === "message"
        && entry.message.role === "user" && "corralRequestId" in entry.message
        ? [[entry.message.corralRequestId, entry.message.content]] : []);
      expect(messages).toEqual([
        ...(preRun ? [["kickoff", [{ type: "text", text: "Start a fresh turn" }]]] : []),
        ...(older ? [["wake", [{ type: "text", text: "Resume the conversation" }]]] : []),
        ["first", [{ type: "text", text: "First after compaction" }]],
        ["second", [{ type: "text", text: "Second after compaction" }]],
      ]);
      if (older) {
        const history = session.sessionManager.getEntries().flatMap(entry => entry.type === "message" && entry.message.role === "user"
          ? [entry.message.content] : []);
        expect(history.slice(-3)).toEqual(["Older follow-up", "First after compaction", "Second after compaction"]
          .map(text => [{ type: "text", text }]));
      }
      expect(await call("queue_state")).toMatchObject({ ok: true, result: { items: [] } });
      expect(host.remoteState(owner).state.activity?.phase).not.toBe("compacting");
      // Even an explicit replay of this command id on a new connection cannot send it again.
      const requests = fx.transport.requests;
      expect(await submit("first", "First after compaction", "steer"))
        .toMatchObject({ ok: true, result: { disposition: "started" } });
      await session.waitForIdle();
      expect(fx.transport.requests).toBe(requests);
    } finally {
      releaseInput.resolve();
      compact.resolve("fixture closed");
      await bridge.close();
      await fx.close();
    }
  });
}

test("a steer crossing automatic compaction does not overtake an older acknowledged input", () => assertRacingSteerOrder(false));
test("a steer still waiting after automatic compaction cannot overtake an older input", () => assertRacingSteerOrder(true));

async function assertRacingSteerOrder(releaseAfterCompaction: boolean) {
  const manual = Promise.withResolvers<void>();
  const manualAt = Promise.withResolvers<void>();
  const automatic = Promise.withResolvers<void>();
  const automaticAt = Promise.withResolvers<void>();
  const inputAt = Promise.withResolvers<void>();
  const releaseInput = Promise.withResolvers<void>();
  const fx = await codeHost("assistant", { catalog: 10, extend(pi) {
    pi.on("input", async event => {
      if (event.text === "racer") {
        inputAt.resolve();
        await releaseInput.promise;
      }
      return { action: "continue" };
    });
    pi.on("session_before_compact", async event => {
      const manualSummary = event.reason === "manual";
      (manualSummary ? manualAt : automaticAt).resolve();
      await (manualSummary ? manual : automatic).promise;
      return { compaction: { summary: "fixture summary", firstKeptEntryId: event.preparation.firstKeptEntryId,
        tokensBefore: event.preparation.tokensBefore } };
    });
  } });
  const { host, events } = fx;
  const session = host.session;
  const file = session.sessionFile!;
  const dir = dirname(file);
  const owner = new RemoteOwner(host, events, new SessionRecord(dir, "A-compact", "assistant", fx.cwd), file, dir);
  installRemote(host, owner, dir);
  const submit = (text: string, busyPolicy: "steer" | "follow_up" = "follow_up") =>
    owner.submit({ origin: "owner", busyPolicy, inputId: text, text });
  const transcriptIds = () => session.sessionManager.getEntries().flatMap(entry => entry.type === "message"
    && entry.message.role === "user" && "corralRequestId" in entry.message ? [entry.message.corralRequestId] : []);
  try {
    session.settingsManager.applyOverrides({ compaction: { enabled: false, keepRecentTokens: 1 } });
    await fx.turn([{ text: "retained reply" }], "retained prompt");
    const compaction = session.compact();
    void compaction.catch(() => {});
    await manualAt.promise;
    expect(await submit("first")).toEqual({ disposition: "queued" });
    expect(await submit("older")).toEqual({ disposition: "queued" });
    fx.transport.script([
      { toolCalls: [{ callId: "hold", name: "fixture_hold", arguments: { name: "race" } }] },
      { text: "over threshold", usage: { input: session.model!.contextWindow - 10_000, output: 3 } },
      { text: "older answer" }, { text: "racer answer" }, { text: "last answer" },
    ]);
    manual.resolve();
    await compaction;
    const gate = fx.holds.get("race");
    await gate.started;
    session.settingsManager.applyOverrides({ compaction: { enabled: true, reserveTokens: 100_000 } });
    const racing = submit("racer", "steer");
    await inputAt.promise;
    gate.release("done");
    await automaticAt.promise;
    expect(await submit("last")).toEqual({ disposition: "queued" });
    if (releaseAfterCompaction) {
      automatic.resolve();
      await session.waitForIdle();
    }
    releaseInput.resolve();
    expect(await racing).toEqual({ disposition: "queued" });
    const queued = owner.queueState(10);
    const last = nextEvent(host.liveEvents.events, event => event.kind === "live_input"
      && event.input === "last" && event.state === "started");
    automatic.resolve();
    await last;
    await session.waitForIdle();
    expect(transcriptIds()).toEqual(["first", "older", "racer", "last"]);
    expect(queued).toMatchObject({ items: ["older", "racer", "last"].map(item => ({ item, mode: "follow_up" })) });
    expect(owner.queueState(10)).toMatchObject({ items: [] });
  } finally {
    releaseInput.resolve();
    manual.resolve();
    automatic.resolve();
    await fx.close();
  }
}
