import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { ACP_RECORD_NAME, AcpJournal } from "./journal.ts";
import { choices, type AcpSessionSettings } from "./options.ts";

function settings(current_value: string): AcpSessionSettings {
  return { requested: { mode: "ask" }, options: [{
    id: "native-mode", name: "Mode", category: "mode", current_value,
    values: [{ id: "ask", name: "Ask" }, { id: "build", name: "Build" }],
  }] };
}

test("the private journal durably saves an owner option receipt and negotiated settings", () => {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), "acp-option-journal-")));
  try {
    const journal = AcpJournal.create({ version: 1, sessionId: "B-fixture", role: "build", cwd: dir, dir,
      socket: join(dir, "host.sock"), profile: "fixture", argv: ["local-fixture"], options: { mode: "ask" },
      interaction: "attended" }, { instance_id: "generation", pid: process.pid });
    try {
      const agent_session_id = "private-session";
      journal.ready({ agent_session_id, settings: settings("ask"), options: { mode: "ask" } });
      const receipt = { actor: "owner:device", config_id: "native-mode", old_value: "ask", new_value: "build" };
      const snapshot = { agent_session_id, settings: settings("build"), options: { mode: "build" } } as const;
      assert.throws(() => journal.optionChanged({ ...receipt, old_value: "stale" }, snapshot), { reason: "journal_invalid" });
      journal.optionChanged(receipt, snapshot);
      const entry = JSON.parse(readFileSync(journal.transcriptPath, "utf8"));
      assert.deepEqual(entry.acpOptionReceipt, receipt);
      assert.deepEqual(entry.acpSettings, snapshot.settings);
      assert.deepEqual(JSON.parse(readFileSync(join(dir, ACP_RECORD_NAME), "utf8")).settings, snapshot.settings);
    } finally { journal.close("stopped"); }
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test("ambiguous, unsafe and over-budget catalogs do not advertise writable selections", () => {
  const value = { id: "mode", type: "select", category: "mode", currentValue: "xx", options: [{ value: "xx" }] };
  assert.deepEqual(choices([value, value], {}, {}, {}), []);
  assert.deepEqual(choices([{ ...value, options: [{ value: "xx" }, { value: "bad\u202e" }] }], {}, {}, {}), []);
  const oversized = Array.from({ length: 50 }, (_, i) => ({ ...value, id: `mode-${i}`, name: "x".repeat(192) }));
  assert.deepEqual(choices(oversized, {}, {}, {}), []);
});
