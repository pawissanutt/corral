import assert from "node:assert/strict";
import { test } from "node:test";
import { RemoteRegistry } from "../host/remote/registry.ts";
import { AcpPermissions, registerAcpPermissions } from "./permissions.ts";
import { ACP_QUESTION_TIMEOUT_MS, AcpQuestions } from "./questions.ts";
import type { AcpQuestionRequest } from "./session.ts";

function fixture(attended = true) {
  let turn = 1;
  let sequence = 0;
  let now = 0;
  let receipts = 0;
  const timers = new Map<() => void, number>();
  const open = () => ({ sessionId: "session", turn });
  const changed = () => {};
  const questions = new AcpQuestions({ generation: "gen", attended, open, changed,
    clock: { now: () => now, after: (ms, task) => {
      timers.set(task, now + ms);
      return () => timers.delete(task);
    } },
  });
  const permissions = new AcpPermissions({ generation: "gen", attended, open, changed,
    audit: () => { receipts++; }, fault: () => assert.fail("permission audit fault") });
  const registry = new RemoteRegistry();
  registerAcpPermissions(registry, permissions, questions);
  return {
    questions, receipts: () => receipts,
    hold: (field: Omit<AcpQuestionRequest["field"], "name"> = { maxBytes: 1024 }, signal = new AbortController().signal) =>
      questions.hold({ requestId: ++sequence, sessionId: "session", message: "Which check?", field: { name: "check", ...field } }, signal),
    card: () => questions.cards()[0]!,
    answer: (card: string, args: Record<string, unknown> = {}) => registry.get("card_answer")!({ card, ...args }),
    nextTurn: () => ++turn,
    advance(ms: number, fireTimers: boolean) {
      now += ms;
      if (fireTimers) for (const [task, due] of timers) if (now >= due) task();
    },
  };
}

const choose = (option: string) => ({ answers: [{ options: [option] }] });
const write = (text: string) => ({ answers: [{ text }] });

test("ACP question accepts only one offered option and never creates a permission receipt", async () => {
  const f = fixture();
  const value = "a".repeat(90);
  const pending = f.hold({ maxBytes: 1024, minChars: 2, maxChars: 90, choices: [value, "no"], choiceTitles: ["Yes", "No"] });
  const card = f.card();
  const id = card.id;
  assert.match(id, /^acp-question:gen:[a-f0-9]{8}-(?:[a-f0-9]{4}-)4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/);
  assert.deepEqual(card.questions[0]?.options[0], { id: "@1", label: "Yes", destructive: false });
  assert.equal(card.questions[0]?.free_text, false);
  assert.equal(card.questions[0]?.min_chars, undefined);
  assert.equal(card.questions[0]?.max_chars, undefined);
  assert.equal(Date.parse(card.expires_at!) - Date.parse(card.opened_at), ACP_QUESTION_TIMEOUT_MS);
  assert.deepEqual(f.answer(id.replace(":gen:", ":old:"), choose("@1")), { status: "missing" });
  assert.throws(() => f.answer(id, choose("allow_once")));
  assert.throws(() => f.answer(id, write("Yes")));
  assert.throws(() => f.answer(id, { answers: [{ options: ["@1"], text: "also text" }] }));
  assert.deepEqual(f.answer(id, { ...choose("@1"), device: "first" }), { status: "answered" });
  assert.deepEqual(f.answer(id, { ...choose("no"), device: "second" }), { status: "missing" });
  assert.deepEqual(await pending, { action: "accept", value });
  assert.deepEqual(f.questions.briefs(), []);
  assert.equal(f.receipts(), 0);
});

test("ACP free text applies both the field limits and the Unicode byte cap; dismiss declines", async () => {
  const f = fixture();
  const pending = f.hold({ maxBytes: 9, minChars: 2, maxChars: 3 });
  const id = f.card().id;
  for (const invalid of ["夏", "🌿", "abcd", "", "\uD800", "🌿🌿夏"]) assert.throws(() => f.answer(id, write(invalid)));
  assert.equal(f.card().questions[0]?.free_text, true);
  assert.equal(f.card().questions[0]?.min_chars, 2);
  assert.equal(f.card().questions[0]?.max_chars, 3);
  assert.throws(() => f.answer(id, choose("some-option")));
  assert.deepEqual(f.answer(id, write("夏夏夏")), { status: "answered" });
  assert.deepEqual(await pending, { action: "accept", value: "夏夏夏" });
  const toDismiss = f.hold();
  const next = f.card().id;
  assert.equal(f.card().questions[0]?.min_chars, undefined);
  assert.equal(f.card().questions[0]?.max_chars, undefined);
  assert.throws(() => f.answer(next, write("x".repeat(1025))));
  assert.deepEqual(f.answer(next, { dismiss: true, answers: [] }), { status: "dismissed" });
  assert.deepEqual(await toDismiss, { action: "decline" });
});

test("ACP questions resolve without an answer at deadline, turn change, cancellation and host shutdown", async () => {
  for (const end of ["timer", "deadline", "turn", "cancel", "shutdown"] as const) {
    const f = fixture();
    const signal = new AbortController();
    const pending = f.hold(undefined, signal.signal);
    const id = f.card().id;
    if (end === "turn") f.nextTurn();
    else if (end === "cancel") signal.abort("cancelled");
    else if (end === "shutdown") f.questions.close();
    else f.advance(ACP_QUESTION_TIMEOUT_MS, end === "timer");
    assert.deepEqual(f.answer(id, write("too late")), { status: "expired" });
    assert.deepEqual(await pending, { action: "cancel" });
    assert.deepEqual(f.questions.briefs(), []);
    assert.equal(f.receipts(), 0);
  }
  const unattended = fixture(false);
  assert.deepEqual(await unattended.hold(), { action: "decline" });
  assert.deepEqual(unattended.questions.briefs(), []);
});
