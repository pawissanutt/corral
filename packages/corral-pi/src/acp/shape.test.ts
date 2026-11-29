import assert from "node:assert/strict";
import { test } from "node:test";
import { boundResult, toolResultBody, unifiedPatch } from "./shape.ts";

test("unifiedPatch keeps the changed lines with their context", () => {
  assert.equal(unifiedPatch("f", "a\nb\nc\n", "a\nB\nc\n"),
    "--- a/f\n+++ b/f\n@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n");
  assert.equal(unifiedPatch("f", "same\n", "same\n"), "");
  // Only the final newline changed: still a patch, marked as unified diffs do.
  assert.equal(unifiedPatch("f", "a\n", "a"),
    "--- a/f\n+++ b/f\n@@ -1,1 +1,1 @@\n-a\n+a\n\\ No newline at end of file\n");
});

test("boundResult drops the raw output before anything else", () => {
  const body = toolResultBody({ title: "run", rawInput: { command: "ls" }, rawOutput: "x".repeat(200 * 1024),
    content: [{ text: "listing" }] }, "execute");
  const bounded = boundResult(body, 60 * 1024);
  assert.equal(bounded.details.output, undefined);
  assert.deepEqual(bounded.details.input, { command: "ls" });
  assert.deepEqual(bounded.content, [{ type: "text", text: "listing" }]);
});
