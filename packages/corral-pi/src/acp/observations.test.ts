import assert from "node:assert/strict";
import { test } from "node:test";
import { EMPTY_OBSERVATIONS, replaceObservation } from "./observations.ts";

const command = (name: string, description = "") => ({ name, description });

test("the command catalog replaces, drops every duplicate and unsafe spelling, and freezes its rows", () => {
  const first = replaceObservation(EMPTY_OBSERVATIONS, "commands", { availableCommands: [command("old")] });
  const next = replaceObservation(first, "commands", { availableCommands: [
    command("duplicate"), command("DUPLICATE"), command("duplicate"), command("with space"), command("with\tTab"),
    command("with\x00Null"), command("zero\u200bWidth"), command("/leading-slash"), command(""), command("bad\uD800"),
    { name: "Explain:Résumé", description: "\x1b[31mhello\x1b[0m\nworld\u202e", input: { hint: "<topic>" } },
    { name: "bounded", description: "x".repeat(513), input: { hint: "夏".repeat(200) } },
  ] });
  assert.deepEqual(next.commands, [
    command("DUPLICATE"), { name: "Explain:Résumé", description: "hello world", hint: "<topic>" },
    { name: "bounded", description: "x".repeat(512), hint: "夏".repeat(170) },
  ]);
  assert.ok(Object.isFrozen(next) && Object.isFrozen(next.commands) && next.commands.every(Object.isFrozen));
  assert.deepEqual(first.commands, [command("old")]);
});

test("empty, malformed, and over-budget replacements never keep executable commands", () => {
  const initial = replaceObservation(EMPTY_OBSERVATIONS, "commands", { availableCommands: [command("old")] });
  const limit = Array.from({ length: 200 }, (_, i) => command(`cmd-${i}`));
  assert.equal(replaceObservation(initial, "commands", { availableCommands: limit }).commands.length, 200);
  for (const availableCommands of [undefined, "wrong", [], [{ name: "broken" }], [command("valid"), null],
    [{ ...command("wrong-input"), input: { hint: 123 } }], [...limit, command("too-many")],
    limit.map(row => ({ ...row, description: "x".repeat(512) }))]) {
    assert.deepEqual(replaceObservation(initial, "commands", { availableCommands }).commands, []);
  }
});

test("plan and title are bounded, clean replacement observations", () => {
  const initial = replaceObservation(EMPTY_OBSERVATIONS, "plan", { entries: [
    { content: "夏".repeat(180), priority: "high", status: "pending" },
    { content: "Build", status: "in_progress" }, { content: "Test", status: "completed" },
  ] });
  assert.deepEqual(initial.plan, [
    { content: "夏".repeat(166), priority: "high", status: "pending" },
    { content: "Build", status: "in_progress" }, { content: "Test", status: "completed" },
  ]);
  assert.ok(Object.isFrozen(initial.plan) && initial.plan?.every(Object.isFrozen));
  assert.deepEqual(replaceObservation(initial, "plan", { entries: [] }).plan, []);
  for (const entries of [null, [{ content: "Unknown", status: "done" }],
    [{ content: 123, status: "pending" }], Array(101).fill({ content: "fine", status: "pending" })]) {
    assert.equal(replaceObservation(initial, "plan", { entries }).plan, undefined);
  }
  const titled = replaceObservation(initial, "title", { title: "  \x1b[32mBuild\x1b[0m\r\n\u202e now\x07  " });
  assert.equal(titled.title, "Build  now");
  assert.equal(titled.plan, initial.plan);
  assert.equal(replaceObservation(titled, "title", { title: "夏".repeat(200) }).title, "夏".repeat(170));
  assert.equal(replaceObservation(titled, "title", { title: "\x00" }).title, undefined);
});

test("usage validates 80/100, allows over-context usage, and omits only invalid cost", () => {
  const initial = replaceObservation(EMPTY_OBSERVATIONS, "usage", { used: 80, size: 100, cost: { amount: 0.012, currency: "USD" } });
  assert.deepEqual(initial.usage, { used: 80, size: 100, cost: { amount: 0.012, currency: "USD" } });
  assert.ok(Object.isFrozen(initial.usage) && Object.isFrozen(initial.usage?.cost));
  for (const cost of [null, { amount: -0.01, currency: "USD" }, { amount: Infinity, currency: "USD" },
    { amount: 0, currency: "US1" }, { amount: 0, currency: "USD\n" }, { amount: 0, currency: "VeryLarge" }]) {
    assert.deepEqual(replaceObservation(initial, "usage", { used: 105, size: 100, cost }).usage, { used: 105, size: 100 });
  }
  for (const [used, size] of [[-1, 100], [0, 0], [0, -1], [1.5, 100], [80, 99.5], ["80", 100],
    [Number.MAX_SAFE_INTEGER + 1, 100], [80, Number.MAX_SAFE_INTEGER + 1]]) {
    assert.equal(replaceObservation(initial, "usage", { used, size }).usage, undefined);
  }
});
