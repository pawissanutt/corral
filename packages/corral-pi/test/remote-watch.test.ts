import { expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { EventLog } from "../src/bridge/events.ts";
import { FRAME_MAX_BYTES } from "../src/bridge/protocol.ts";
import { startBridge } from "../src/bridge/server.ts";
import { LiveEvents } from "../src/host/live-events.ts";
import { connect, testHandlers } from "./support/bridge-client.ts";

test("watch_since keeps independent paging and only returns lifecycle metadata", async () => {
  const dir = mkdtempSync(join(tmpdir(), "corral-watch-"));
  const hello = { protocol: 2, role: "build", session_id: "B-watch", session_file: join(dir, "pi.jsonl"), pid: process.pid };
  const events = new EventLog(8);
  const live = new LiveEvents(2);
  const handlers = testHandlers({ hello: () => hello });
  const bridge = await startBridge({ path: join(dir, "host.sock"), sessionId: hello.session_id, events, handlers, liveEvents: live });
  const client = await connect(bridge.path);
  const read = (command: string, args?: Record<string, unknown>) => client.request({ version: 2, id: "watch", command, args });
  try {
    for (let i = 0; i < 9; i++) events.emit("fixture", { text: "x".repeat(8000) });
    for (let i = 0; i < 3; i++) live.events.emit("live_text", { turn: 1, message: 1, offset: i, text: "x" });
    const oldLifecycle = (await read("events_since", { seq: 0 })).result!;
    expect(oldLifecycle.more).toBeTrue();
    const oldLive = (await read("live_since", { seq: 1 })).result!;
    const bundled = await read("watch_since", { lifecycle: 0, live: 1 });
    expect(bundled.ok).toBeTrue();
    expect(bundled.wireBytes).toBeLessThanOrEqual(FRAME_MAX_BYTES);
    const { instance, ...page } = bundled.result!;
    expect(typeof instance).toBe("string");
    expect(page).toEqual({ hello, lifecycle: { last: oldLifecycle.last, next: oldLifecycle.next, gap: oldLifecycle.gap }, live: oldLive });
    const next = await read("watch_since", { lifecycle: oldLifecycle.next, live: oldLive.next });
    expect(next.result).toMatchObject({ instance: bundled.result?.instance,
      lifecycle: { last: 9, next: 9 }, live: { last: 3, next: 3, events: [] } });
    expect((await read("hello")).result).toMatchObject({ watch_since: true });
    bridge.attach(handlers, live);
    const reattached = await read("watch_since", { lifecycle: 9, live: 3 });
    expect(reattached.ok).toBeTrue();
    expect(reattached.result?.instance).not.toBe(bundled.result?.instance);
  } finally {
    client.close();
    live.close();
    await bridge.close();
    rmSync(dir, { recursive: true, force: true });
  }
});
