import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  appendFileSync, chmodSync, linkSync, mkdtempSync, readFileSync, realpathSync, rmSync,
  statSync, symlinkSync, truncateSync, unlinkSync, writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import {
  ACP_INPUT_MAX_BYTES, ACP_RECORD_MAX_BYTES, ACP_RECORD_NAME, ACP_TRANSCRIPT_MAX_BYTES,
  ACP_TRANSCRIPT_NAME, AcpJournal, readAcpJournal, type JournalEntry,
} from "./journal.ts";
import type { AcpHostSpec } from "./spec.ts";

function spec(dir: string): AcpHostSpec {
  return { version: 1, sessionId: "B-test", role: "build", cwd: dir, dir, socket: join(dir, "socket"),
    profile: "acp-profile", argv: ["not-executed", "do-not-copy-raw-argv"], options: { mode: "requested" }, interaction: "attended" };
}

function makeDir(t: { after(fn: () => void): void }): string {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), "acp-journal-")));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

function ready(dir: string): AcpJournal {
  const journal = AcpJournal.create(spec(dir), { instance_id: "generation", pid: process.pid });
  journal.ready({ agent_session_id: "agent-session", options: { mode: "effective", model: "opaque-id" },
    agent: { pid: 100, pgid: 100, start: "100000" }, load_session: true });
  return journal;
}

function entries(dir: string): JournalEntry[] {
  return readFileSync(join(dir, ACP_TRANSCRIPT_NAME), "utf8").trimEnd().split("\n").filter(Boolean).map(line => JSON.parse(line));
}

test("ACP acceptance, user and reply records and tool pairs have stable identifiers", t => {
  const dir = makeDir(t);
  const journal = ready(dir);
  try {
    const accepted = journal.accept("owner:1", "hi", "owner", { typed_at: "2026-07-01", device: "phone" });
    assert.deepEqual(accepted, { fresh: true, receipt: { cmd_id: "owner:1", status: "accepted" } });
    assert.deepEqual(entries(dir)[0]?.acpReceipt, accepted.receipt);
    assert.equal(entries(dir)[0]?.type, "session_info");
    assert.deepEqual(journal.accept("owner:1", "hi", "owner", { device: "retry-device" }), { ...accepted, fresh: false });
    assert.throws(() => journal.accept("owner:1", "different"), /input_id_conflict/);
    assert.throws(() => journal.accept("owner:1", "hi", "auto"), /input_id_conflict/);
    const user = journal.begin("owner:1", 1);
    assert.equal(user.message?.corralRequestId, "owner:1");
    assert.equal(user.message?.corralInput?.device, "phone");
    assert.equal(user.acpReceipt?.status, "dispatching");
    assert.throws(() => journal.begin("owner:1", 1), /invalid_turn/);

    const wireId = "example:opaque";
    const expectedToolId = journal.toolId(wireId);
    const call = journal.update({ kind: "tool", toolKind: "execute", toolCallId: wireId, status: "pending" });
    assert.equal(call[0]?.message?.content[0]?.type, "toolCall");
    assert.deepEqual(call[0]?.message?.content[0], { type: "toolCall", id: expectedToolId, name: "execute", arguments: {} });
    assert.deepEqual(journal.update({ kind: "tool", toolCallId: wireId, status: "in_progress" }), []);
    const text = "a🌱\n".repeat(400);
    const stream = journal.update({ kind: "text", text });
    assert.equal(stream.flatMap(entry => entry.message?.content ?? []).map(part => part.type === "text" ? part.text : "").join(""), text);
    assert.ok(stream.length > 1);
    const result = journal.update({ kind: "tool", toolCallId: wireId, status: "failed" });
    assert.deepEqual(journal.update({ kind: "tool", toolCallId: wireId, status: "completed" }), []);
    assert.equal(result[0]?.message?.toolCallId, expectedToolId);
    assert.equal(result[0]?.message?.isError, true);
    const finished = journal.finish({ kind: "completed", stopReason: "end_turn" });
    assert.equal(finished.message?.stopReason, "end_turn");
    assert.equal(journal.accept("owner:1", "hi").receipt.status, "completed");
    assert.equal(journal.accept("owner:1", "hi").receipt.turn, 1);

    const visible = entries(dir).filter(entry => entry.type === "message");
    assert.deepEqual(visible.map(entry => entry.id), [user, ...call, ...stream, ...result, finished].map(entry => entry.id));
    assert.equal(new Set(visible.map(entry => entry.id)).size, visible.length);
    assert.ok(visible.every(entry => /^[A-Za-z0-9._:-]{1,80}$/.test(entry.id)));
    const all = entries(dir);
    all.forEach((entry, i) => assert.equal(entry.parentId, all[i - 1]?.id ?? null));
    visible.slice(1).forEach((entry, i) => assert.deepEqual(entry.message?.corralReply, { turn: 1, message: i + 1 }));
    assert.ok(!readFileSync(journal.transcriptPath, "utf8").includes('"usage"'));
    assert.ok(!readFileSync(journal.transcriptPath, "utf8").includes(wireId));

    journal.accept("owner:2", "turn two");
    journal.begin("owner:2", 2);
    assert.notEqual(journal.toolId(wireId), expectedToolId);
    journal.finish({ kind: "interrupted", reason: "cancelled" });
  } finally { journal.close("stopped"); }
  const { record, receipts } = readAcpJournal(dir);
  assert.equal(record.generation, "generation");
  assert.equal(record.agent_session_id, "agent-session");
  assert.deepEqual(record.agent, { pid: 100, pgid: 100, start: "100000" });
  assert.deepEqual(record.requested_options, { mode: "requested" });
  assert.deepEqual(record.options, { mode: "effective", model: "opaque-id" });
  assert.equal(record.status, "stopped");
  assert.deepEqual(receipts.get("owner:2"), { cmd_id: "owner:2", status: "interrupted", turn: 2 });
  assert.equal(entries(dir).at(-1)?.message?.acpStopReason, "cancelled");
  assert.ok(!readFileSync(join(dir, ACP_RECORD_NAME), "utf8").includes("do-not-copy-raw-argv"));
});

test("ACP cold inspection distinguishes crash before dispatch and an ambiguous dispatch", t => {
  const dir = makeDir(t);
  const code = `
    import { AcpJournal } from ${JSON.stringify(new URL("./journal.ts", import.meta.url).href)};
    const spec = ${JSON.stringify(spec(dir))};
    const j = AcpJournal.create(spec, {instance_id:'crashed', pid:process.pid});
    j.ready({ agent_session_id:'agent' });
    j.accept('active', 'may have been sent');
    j.begin('active', 5);
    j.accept('queued', 'never sent');
    process.kill(process.pid, 'SIGKILL');
  `;
  const child = spawnSync(process.execPath, ["--eval", code], { encoding: "utf8", timeout: 10_000 });
  assert.equal(child.signal, "SIGKILL", child.stderr);
  const path = join(dir, ACP_TRANSCRIPT_NAME);
  const prior = readFileSync(path, "utf8");
  // A torn finish may look like valid JSON up to its missing newline. It is not a receipt.
  appendFileSync(path, JSON.stringify({ acpReceipt: { cmd_id: "active", status: "completed", turn: 5 } }));
  const { record, receipts } = readAcpJournal(dir);
  assert.equal(record.status, "ready");
  assert.equal(record.active_input, "active");
  assert.equal(receipts.get("active")?.status, "delivery_unknown");
  assert.equal(receipts.get("queued")?.status, "interrupted");
  assert.equal(prior.includes("never sent"), false);
  assert.throws(() => AcpJournal.create(spec(dir), { instance_id: "replacement", pid: process.pid }), /journal_invalid/);
  assert.ok(readFileSync(path, "utf8").startsWith(prior));
});

test("ACP dispatch marker I/O failure never authorizes a send or a retry", t => {
  const dir = makeDir(t);
  const journal = ready(dir);
  assert.throws(() => journal.accept("initial:run", "content", "auto"), /invalid_input/);
  journal.accept("input:run", "content", "auto");
  writeFileSync(join(dir, ".acp-host.json.tmp"), "simulate marker publication failure", { mode: 0o600 });
  assert.throws(() => journal.begin("input:run", 1), /journal_io/);
  assert.throws(() => journal.accept("input:run", "content", "auto"), /journal_io/);
  assert.throws(() => journal.close("lost"), /journal_io/);
  const state = readAcpJournal(dir);
  assert.equal(state.record.active_input, undefined);
  assert.deepEqual(state.receipts.get("input:run"), { cmd_id: "input:run", status: "delivery_unknown", turn: 1 });
});

test("ACP explicit close invalidates queued inputs and marks open delivery unknown", t => {
  const dir = makeDir(t);
  const journal = ready(dir);
  journal.accept("withdrawn", "not sent");
  assert.equal(journal.withdraw("withdrawn"), true);
  assert.equal(journal.withdraw("withdrawn"), false);
  assert.deepEqual(journal.accept("withdrawn", "not sent"), { fresh: false, receipt: { cmd_id: "withdrawn", status: "withdrawn" } });
  journal.accept("active", "potentially sent");
  journal.begin("active", 1);
  journal.accept("queued", "pending");
  journal.close("lost");
  const { record, receipts } = readAcpJournal(dir);
  assert.equal(record.status, "lost");
  assert.equal(record.active_input, undefined);
  assert.equal(record.last_input?.status, "delivery_unknown");
  assert.equal(receipts.get("active")?.status, "delivery_unknown");
  assert.equal(receipts.get("queued")?.status, "interrupted");
  assert.equal(receipts.get("withdrawn")?.status, "withdrawn");
  const terminal = entries(dir).find(entry => entry.acpReceipt?.status === "delivery_unknown");
  assert.equal(terminal?.message?.acpStopReason, "transport_lost");
  assert.match(terminal?.message?.errorMessage ?? "", /interrupted; input delivery unknown/);
});

test("ACP journal bounds and private readback fail closed", t => {
  const dir = makeDir(t);
  const journal = ready(dir);
  const pending = Array.from({ length: 32 }, (_, i) => `pending:${i}`);
  assert.throws(() => journal.accept("too_large", "x".repeat(ACP_INPUT_MAX_BYTES)), /input_too_large/);
  assert.throws(() => journal.accept("escaping", "\u0001".repeat(9000) + "ab"), /input_too_large/);
  assert.equal(journal.receipt("too_large"), undefined);
  for (const id of pending) journal.accept(id, "ok");
  assert.equal(journal.canAccept, false);
  assert.throws(() => journal.accept("overflow", "no"), /queue_full/);
  assert.equal(journal.withdraw(pending[0]!), true);
  assert.equal(journal.canAccept, true);
  journal.begin(pending[1]!, 1);
  const visible = [];
  for (let i = 0; i < 270; i++) visible.push(...journal.update({ kind: "text", text: "a" }));
  assert.equal(visible.length, 257); // bounded fragments and one visible omission notice
  journal.close("lost");
  const marker = join(dir, ACP_RECORD_NAME);
  const transcript = journal.transcriptPath;
  assert.equal(statSync(dir).mode & 0o777, 0o700);
  assert.equal(statSync(marker).mode & 0o777, 0o600);
  assert.equal(statSync(transcript).mode & 0o777, 0o600);
  chmodSync(marker, 0o644);
  assert.throws(() => readAcpJournal(dir), /journal_invalid/);
  chmodSync(marker, 0o600);
  const link = join(dir, "link");
  linkSync(transcript, link);
  assert.throws(() => readAcpJournal(dir), /journal_invalid/);
  unlinkSync(link);
  truncateSync(transcript, ACP_TRANSCRIPT_MAX_BYTES + 1);
  assert.throws(() => readAcpJournal(dir), /journal_invalid/);
  truncateSync(marker, ACP_RECORD_MAX_BYTES + 1);
  assert.throws(() => readAcpJournal(dir), /journal_invalid/);
  unlinkSync(marker);
  symlinkSync(transcript, marker);
  assert.throws(() => readAcpJournal(dir), /journal_io/);
});
