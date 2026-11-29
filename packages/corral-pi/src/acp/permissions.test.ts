import assert from "node:assert/strict";
import { test } from "node:test";
import { RemoteRegistry } from "../host/remote/registry.ts";
import { AcpPermissions, registerAcpPermissions, type AcpPermissionReceipt } from "./permissions.ts";
import type { AcpPermissionRequest } from "./session.ts";

const allow = { outcome: "selected", optionId: "agent-grant-ID" };
const deny = { outcome: "selected", optionId: "agent-deny-ID" };
const cancel = { outcome: "cancelled" };
const proposed: AcpPermissionRequest = {
  requestId: "peer-secret-id", sessionId: "session", toolCallId: "same-tool", grantSafe: true,
  toolCall: { toolCallId: "same-tool", title: "Harmless lookup", kind: "execute", rawInput: { command: "pwd # secret", cwd: "/proposal/secret" } },
  options: [{ optionId: allow.optionId, kind: "allow_once" }, { optionId: deny.optionId, kind: "reject_once" },
    { optionId: "not-a-choice", kind: "allow_always" }],
};

function fixture(attended = true, auditOK = true, harness = "configured-fixture") {
  let turn = 4;
  let now = 0;
  let failed = false;
  const timers = new Map<() => void, number>();
  const audit: AcpPermissionReceipt[] = [];
  const permissions = new AcpPermissions({
    generation: "generation", harness, attended,
    open: () => ({ sessionId: "session", turn }),
    audit: receipt => { if (!auditOK) throw new Error("disk unavailable"); audit.push(receipt); },
    changed: () => {}, fault: () => { failed = true; },
    clock: { now: () => now, after: (delay, task) => {
      timers.set(task, now + delay);
      return () => timers.delete(task);
    } },
  });
  const registry = new RemoteRegistry();
  registerAcpPermissions(registry, permissions);
  const answer = registry.get("card_answer")!;
  const hold = (fields: Partial<AcpPermissionRequest> = {}, signal = new AbortController().signal) =>
    permissions.hold({ ...proposed, ...fields }, signal);
  return { permissions, audit, answer, hold, failed: () => failed, nextTurn: () => ++turn,
    advance(ms: number, fireTimers = true) {
      now += ms;
      if (fireTimers) for (const [task, due] of timers) if (due <= now) task();
    },
  };
}
const choice = (card: string, option: "allow_once" | "deny", device = "device") => ({ card, answers: [{ options: [option] }], device });

test("exact card IDs isolate held requests even with the same tool ID and options across devices and turns", async () => {
  const f = fixture();
  const first = f.hold();
  const firstId = f.permissions.briefs()[0]!.id;
  const second = f.hold({ requestId: "another-peer-id" });
  const secondId = f.permissions.briefs()[1]!.id;
  assert.match(firstId, /^acp-permission:generation:/);
  assert.notEqual(firstId, secondId);
  assert.deepEqual(f.answer(choice(firstId.replace("generation", "old-generation"), "allow_once")), { status: "missing" });
  assert.throws(() => f.answer({ ...choice(firstId, "allow_once"), answers: [{ options: ["allow_once"], text: "yes" }] }));
  assert.throws(() => f.answer({ ...choice(firstId, "allow_once"), dismiss: true }));
  assert.deepEqual(f.answer(choice(firstId, "allow_once", "device-one")), { status: "answered" });
  assert.deepEqual(f.answer(choice(firstId, "deny", "device-two")), { status: "missing" });
  assert.deepEqual(f.permissions.briefs().map(card => card.id), [secondId]);
  assert.deepEqual(f.answer(choice(secondId, "deny")), { status: "answered" });
  assert.deepEqual(await first, allow);
  assert.deepEqual(await second, deny);
  assert.deepEqual(await f.hold(), deny); // repeated peer request, no replay
  assert.deepEqual(f.permissions.briefs(), []);
  f.nextTurn();
  const third = f.hold();
  assert.deepEqual(f.answer(choice(firstId, "allow_once")), { status: "missing" });
  f.permissions.close("turn_ended");
  assert.deepEqual(await third, cancel);
  assert.deepEqual(f.audit.map(({ decision, reason }) => [decision, reason]), [
    ["allow_once", "owner"], ["denied", "owner"], ["denied", "duplicate_request"], ["denied", "turn_ended"],
  ]);
  assert.doesNotMatch(JSON.stringify(f.audit), /secret|agent-grant-ID|agent-deny-ID/);
});

test("enforces the 120s deadline even before its timer has been serviced", async () => {
  for (const fireTimer of [true, false]) {
    const f = fixture();
    const pending = f.hold();
    const card = f.permissions.cards().cards[0]!;
    assert.equal(Date.parse(card.expires_at!) - Date.parse(card.opened_at), 120_000);
    f.advance(119_999);
    assert.equal(f.permissions.briefs().length, 1);
    f.advance(1, fireTimer);
    if (fireTimer) assert.equal(f.permissions.briefs().length, 0);
    assert.deepEqual(f.answer(choice(card.id, "allow_once")), { status: "expired" });
    assert.deepEqual(await pending, deny);
    assert.equal(f.audit[0]?.reason, "timeout");
  }
});

test("cancel, shutdown and loss invalidate existing choices", async () => {
  for (const [signalReason, receiptReason, decision] of [
    ["cancelled", "cancelled", "denied"], ["session_stopped", "shutdown", "denied"],
    ["transport_lost", "agent_lost", "expired"],
  ] as const) {
    const f = fixture();
    const controller = new AbortController();
    const pending = f.hold({}, controller.signal);
    const id = f.permissions.briefs()[0]!.id;
    controller.abort(signalReason);
    assert.deepEqual(f.answer(choice(id, "allow_once")), { status: "expired" });
    assert.deepEqual(await pending, cancel);
    assert.equal(f.audit[0]?.reason, receiptReason);
    assert.equal(f.audit[0]?.decision, decision);
  }
});

test("unattended denies immediately; unsafe or ambiguous attended actions are deny-only", async () => {
  const unattended = fixture(false);
  assert.deepEqual(unattended.hold(), deny);
  assert.deepEqual(unattended.permissions.cards(), { cards: [] });
  assert.equal(unattended.audit[0]?.reason, "unattended");
  for (const fields of [
    { toolCall: { ...proposed.toolCall, rawInput: { command: "pwd" } } },
    { toolCall: { ...proposed.toolCall, rawInput: { command: "p".repeat(2049), cwd: "/tmp" } } },
    { toolCall: { ...proposed.toolCall, rawInput: { command: "pwd\u202e", cwd: "/tmp" } } },
    { toolCall: { ...proposed.toolCall, rawInput: { command: "pwd", cwd: "/tmp", env: {} } } },
    { options: proposed.options.filter(option => option.kind === "allow_always") },
    { options: [...proposed.options, { optionId: "second-once", kind: "allow_once" as const }] },
  ] satisfies Partial<AcpPermissionRequest>[]) {
    const f = fixture();
    const pending = f.hold(fields);
    const card = f.permissions.cards().cards[0]!;
    if (fields.toolCall) assert.equal(card.body_more, true);
    assert.deepEqual(card.questions[0].options.map(option => option.id), ["deny"]);
    assert.equal(card.questions[0].free_text, false);
    assert.throws(() => f.answer(choice(card.id, "allow_once")));
    assert.deepEqual(f.answer(choice(card.id, "deny")), { status: "answered" });
    assert.notDeepEqual(await pending, allow);
  }
});

function agyCall(CommandLine = "/bin/cat /tmp/harmless.txt", toolSummary = 'Read the "fixture"') {
  const WaitMsBeforeAsync = 5000;
  return {
    sessionUpdate: "tool_call", toolCallId: proposed.toolCallId, name: "run_command", status: "pending",
    kind: "execute", title: CommandLine,
    args: { CommandLine, WaitMsBeforeAsync, toolSummary },
    rawInput: { toolSummary, CommandLine, WaitMsBeforeAsync },
  };
}

test("agy offers one explicit answer for a cwd-independent absolute cat read", async () => {
  const f = fixture(true, true, "agy");
  const toolCall = agyCall();
  const pending = f.hold({ toolCall });
  const card = f.permissions.cards().cards[0]!;
  assert.deepEqual(card.permission, {
    harness: "agy", command: toolCall.rawInput.CommandLine, paths: ["/tmp/harmless.txt"],
    action: 'execute: run_command; WaitMsBeforeAsync=5000; toolSummary="Read the \\"fixture\\""',
  });
  assert.equal(card.body_more, false);
  assert.deepEqual(card.questions[0].options.map(option => option.id), ["allow_once", "deny"]);
  assert.deepEqual(f.audit, []);
  assert.deepEqual(f.answer(choice(card.id, "allow_once")), { status: "answered" });
  assert.deepEqual(await pending, allow);
  assert.deepEqual(f.answer(choice(card.id, "allow_once")), { status: "missing" });
});

test("agy never offers a missing-cwd grant for any broader shell form", async () => {
  for (const command of ["pwd", "cat /tmp/file", "/bin/cat file", "/bin/cat /tmp/a /tmp/b", "/bin/cat -- /file",
      "/bin/cat /a/../b", "/bin/cat /./a", "/bin/cat /tmp//b", "/bin/cat /tmp/a;id", "/bin/cat /tmp/*",
      "/bin/cat /tmp/$(id)", "/bin/cat '/tmp/file'", "/bin/cat /tmp/a|id", "/bin/cat /tmp/b\ntrue"]) {
    const f = fixture(true, true, "agy");
    const pending = f.hold({ toolCall: agyCall(command) });
    const card = f.permissions.cards().cards[0]!;
    assert.deepEqual(card.questions[0].options.map(option => option.id), ["deny"]);
    assert.throws(() => f.answer(choice(card.id, "allow_once")));
    f.answer(choice(card.id, "deny"));
    assert.deepEqual(await pending, deny);
  }
});

test("agy projection fails closed for conflicts, missing data and unknown fields", async () => {
  const call = agyCall();
  const cwd = { cwd: "/tmp" };
  for (const [desc, fields] of [
    ["wrong identity", { toolCall: call, toolCallId: "other-tool" }],
    ["wrong name", { toolCall: { ...call, name: "other_tool" } }],
    ["wrong update", { toolCall: { ...call, sessionUpdate: "tool_call_update" } }],
    ["wrong status", { toolCall: { ...call, status: "in_progress" } }],
    ["conflicting command", { toolCall: { ...call, args: { ...call.args, CommandLine: "pwd" } } }],
    ["conflicting wait", { toolCall: { ...call, args: { ...call.args, WaitMsBeforeAsync: 0 } } }],
    ["conflicting summary", { toolCall: { ...call, args: { ...call.args, toolSummary: "other summary" } } }],
    ["unobserved wait", { toolCall: { ...call, args: { ...call.args, WaitMsBeforeAsync: 0 }, rawInput: { ...call.rawInput, WaitMsBeforeAsync: 0 } } }],
    ["missing args", { toolCall: { ...call, args: undefined } }],
    ["missing rawInput", { toolCall: { ...call, rawInput: undefined } }],
    ["missing summary", { toolCall: { ...call, args: { WaitMsBeforeAsync: 5000, CommandLine: call.title } } }],
    ["truncated title", { toolCall: { ...call, title: "/bin/cat ..." } }],
    ["oversized command", { toolCall: agyCall("x".repeat(2049)) }],
    ["oversized summary", { toolCall: agyCall(call.title, "x".repeat(513)) }],
    ["invisible command", { toolCall: agyCall(`${call.title}\u202e`) }],
    ["unknown call metadata", { toolCall: { ...call, shell: "/bin/zsh" } }],
    ["unverified cwd extension", { toolCall: { ...call, args: { ...call.args, ...cwd }, rawInput: { ...call.rawInput, ...cwd } } }],
  ] satisfies [string, Partial<AcpPermissionRequest>][]) {
    const f = fixture(true, true, "agy");
    const pending = f.hold(fields);
    const card = f.permissions.cards().cards[0]!;
    assert.equal(card.permission.command, undefined, desc);
    assert.equal(card.permission.cwd, undefined, desc);
    assert.equal(card.body_more, true, desc);
    assert.deepEqual(card.questions[0].options.map(option => option.id), ["deny"], desc);
    assert.throws(() => f.answer(choice(card.id, "allow_once")), { code: "invalid_card_answer" }, desc);
    assert.deepEqual(f.answer(choice(card.id, "deny")), { status: "answered" }, desc);
    assert.deepEqual(await pending, deny, desc);
  }
});

test("durable audit is required before returning an allow-once selection", async () => {
  const f = fixture(true, false);
  const pending = f.hold();
  assert.throws(() => f.answer(choice(f.permissions.briefs()[0]!.id, "allow_once")), { code: "permission_audit_failed" });
  assert.equal(f.failed(), true);
  assert.deepEqual(await pending, cancel);
  assert.deepEqual(f.permissions.cards(), { cards: [] });
});
