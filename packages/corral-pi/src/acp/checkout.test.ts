import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { chmodSync, existsSync, lstatSync, mkdirSync, mkdtempSync, realpathSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { BridgeRefusal } from "../bridge/protocol.ts";
import { loadSession } from "../build/session-store.ts";
import { RemoteRegistry } from "../host/remote/registry.ts";
import { resolvedProfile } from "../../test/support/fake-engine.ts";
import { pinAcpChanges } from "./changes.ts";
import { acpCheckoutChanges, prepareAcpCheckout } from "./checkout.ts";
import { readHostSpec } from "./spec.ts";

test("an ACP Build record retains the resolved profile and digest it started with", async () => {
  const root = mkdtempSync(join(realpathSync(tmpdir()), "acp-profile-record-"));
  const id = "B-profile", cwd = join(root, "checkout"), dir = join(root, "build", id);
  let checkout: Awaited<ReturnType<typeof prepareAcpCheckout>> | undefined;
  try {
    mkdirSync(dir, { recursive: true, mode: 0o700 });
    mkdirSync(cwd);
    execFileSync("git", ["init", "-q"], { cwd });
    execFileSync("git", ["-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "--allow-empty", "-qm", "base"], { cwd });
    const profile = resolvedProfile({ name: "fixture", kind: "acp", harness: "peer", model: "defined", effort: "high" });
    const profilePath = join(dir, "profile.json"), specPath = join(dir, "spec.json");
    writeFileSync(profilePath, JSON.stringify(profile), { mode: 0o600 });
    writeFileSync(specPath, JSON.stringify({ version: 1, sessionId: id, instanceId: "test-profile", role: "build", cwd, dir,
      socket: join(dir, "socket"), profile: profile.name, harness: profile.harness, argv: ["unused"],
      options: { model: "override" }, interaction: "attended", checkout: { workspace: root, here: true },
    }), { mode: 0o600 });
    checkout = await prepareAcpCheckout(readHostSpec(specPath, profilePath));
    const record = loadSession(root, id);
    assert.equal(record.profile, profile.name);
    assert.equal(record.profile_digest, profile.digest);
    assert.deepEqual(record.profile_snapshot, profile);
  } finally {
    checkout?.close();
    rmSync(root, { recursive: true, force: true });
  }
});

test("ACP refuses a patch when the checkout is replaced during the read", { skip: process.platform !== "linux" }, async () => {
  const root = mkdtempSync(join(realpathSync(tmpdir()), "acp-checkout-read-"));
  const cwd = join(root, "checkout"), replacement = join(root, "replacement"), dir = join(root, "build", "B-read");
  const path = process.env.PATH;
  let checkout: Awaited<ReturnType<typeof prepareAcpCheckout>> | undefined;
  let changes: ReturnType<typeof acpCheckoutChanges> | undefined;
  try {
    mkdirSync(dir, { recursive: true });
    for (const [repo, body] of [[cwd, "approved"], [replacement, "replacement"]] as const) {
      mkdirSync(repo);
      const run = (...args: string[]) => execFileSync("git", args, { cwd: repo });
      run("init", "-q");
      run("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "--allow-empty", "-qm", "base");
      writeFileSync(join(repo, "note.txt"), `${body}\n`);
    }
    // After Git has listed the original untracked file, replace its checkout before the patch opens it.
    // This interposes only a read command; no provider starts and nothing depends on scheduler timing.
    const bin = join(root, "bin");
    mkdirSync(bin);
    writeFileSync(join(bin, "git"), `#!${process.execPath}
import { renameSync } from "node:fs";
const args = process.argv.slice(2);
const child = Bun.spawnSync(["git", ...args], { stdout: "pipe", stderr: "inherit", env: { ...process.env, PATH: ${JSON.stringify(path)} } });
if (child.exitCode === 0 && args.includes("ls-files") && args.includes("--others")) {
  renameSync(${JSON.stringify(cwd)}, ${JSON.stringify(join(root, "saved"))});
  renameSync(${JSON.stringify(replacement)}, ${JSON.stringify(cwd)});
}
process.stdout.write(child.stdout);
process.exitCode = child.exitCode;
`, { mode: 0o700 });
    process.env.PATH = `${bin}:${path ?? ""}`;
    checkout = await prepareAcpCheckout({ version: 1, sessionId: "B-read", instanceId: "test-read", role: "code", cwd, dir,
      socket: join(dir, "socket"), profile: "fixture", argv: ["unused"], options: {}, interaction: "attended", checkout: { workspace: root, here: true } });
    assert.ok(checkout.changes);
    changes = acpCheckoutChanges(checkout.changes, () => {});
    const registry = new RemoteRegistry();
    changes.register(registry, () => true);
    const read = registry.get("change_file");
    assert.ok(read);
    await assert.rejects(async () => read({ comparison: "session", path: "note.txt" }),
      (error: unknown) => error instanceof BridgeRefusal && error.code === "acp_unavailable");
    assert.ok(existsSync(join(root, "saved")));
    assert.equal(changes.available, false);
  } finally {
    if (path === undefined) delete process.env.PATH;
    else process.env.PATH = path;
    changes?.close();
    checkout?.close();
    rmSync(root, { recursive: true, force: true });
  }
});

async function withPinnedCheckout(tracked: boolean, check: (fixture: {
  changes: ReturnType<typeof pinAcpChanges>; path: string; swapAncestor(): void; moveAncestorOutside(): void; outsideText: string;
}) => Promise<void>, testHooks?: Parameters<typeof pinAcpChanges>[3]) {
  const root = mkdtempSync(join(realpathSync(tmpdir()), "acp-checkout-ancestor-"));
  const cwd = join(root, "checkout"), ancestor = join(cwd, "parent", "child"), outside = join(root, "outside");
  const path = "parent/child/note.txt", outsideText = "outside content";
  let changes: ReturnType<typeof pinAcpChanges> | undefined;
  try {
    mkdirSync(ancestor, { recursive: true });
    mkdirSync(outside);
    writeFileSync(join(outside, "note.txt"), `${outsideText}\nnot part of the checkout\n`);
    const run = (...args: string[]) => execFileSync("git", args, { cwd, encoding: "utf8" });
    run("init", "-q");
    if (tracked) {
      writeFileSync(join(cwd, path), "committed content\n");
      run("add", "--", path);
    }
    run("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "--allow-empty", "-qm", "base");
    const base = run("rev-parse", "HEAD").trim();
    changes = pinAcpChanges(cwd, base, lstatSync(cwd, { bigint: true }), testHooks);
    writeFileSync(join(cwd, path), "checkout content\nstill in the checkout");
    await check({ changes, path, outsideText, swapAncestor() {
      renameSync(ancestor, join(cwd, "saved-child"));
      symlinkSync(outside, ancestor, "dir");
      changes?.verify(); // The pinned root and Git identities did not change.
    }, moveAncestorOutside() { renameSync(ancestor, join(root, "moved-child")); } });
  } finally {
    changes?.close();
    rmSync(root, { recursive: true, force: true });
  }
}

test("ACP untracked counts and patches refuse a symlink ancestor swapped in after enumeration", { skip: process.platform !== "linux" }, async () => {
  await withPinnedCheckout(false, async ({ changes, path, swapAncestor }) => {
    const { signal } = new AbortController();
    assert.equal(await changes.git(["ls-files", "--others", "--exclude-standard", "-z"], signal), `${path}\0`);
    const file = { path, status: "??" };
    assert.deepEqual((await changes.untrackedStats([file], signal)).get(path), { added: 2, removed: 0 });
    assert.equal(await changes.readPatch(file, signal, "session"), [
      `diff --git a/${path} b/${path}`, "new file mode 100644", "--- /dev/null", `+++ b/${path}`,
      "@@ -0,0 +1,2 @@", "+checkout content", "+still in the checkout", "\\ No newline at end of file", "",
    ].join("\n"));

    swapAncestor();
    const counts = await changes.untrackedStats([file], signal);
    const [patch] = await Promise.allSettled([changes.readPatch(file, signal, "session")]);
    assert.deepEqual({ counted: counts.has(path), patch: patch.status }, { counted: false, patch: "rejected" });
  });
});

test("ACP refuses untracked counts and patches if an opened ancestor moves outside the checkout", { skip: process.platform !== "linux" }, async () => {
  const codes: (string | PromiseSettledResult<object>)[] = [];
  for (const [method, renameOn] of [["changes", 1], ["change_file", 2]] as const) {
    let opens = 0;
    let move: (() => void) | undefined;
    await withPinnedCheckout(false, async ({ changes, path, moveAncestorOutside }) => {
      move = moveAncestorOutside;
      const bound = acpCheckoutChanges(changes, () => {}), registry = new RemoteRegistry();
      try {
        bound.register(registry, () => true);
        const read = registry.get(method)!;
        const [result] = await Promise.allSettled([read({ comparison: "session", path })]);
        codes.push(result.status === "rejected" && result.reason instanceof BridgeRefusal ? result.reason.code : result);
        assert.equal(opens, renameOn); // change_file counts first; move only in the patch's own descriptor walk.
      } finally { bound.close(); }
    }, { afterOpenUntrackedParent() { if (++opens === renameOn) move!(); } });
  }
  assert.deepEqual(codes, ["acp_unavailable", "acp_unavailable"]);
});

test("ACP executable untracked patches report the opened file's executable mode", { skip: process.platform !== "linux" }, async () => {
  await withPinnedCheckout(false, async ({ changes, path }) => {
    chmodSync(join(changes.root, path), 0o601); // Any execute bit, not just the owner's.
    const { signal } = new AbortController();
    assert.match(await changes.readPatch({ path, status: "??" }, signal, "session"), /^new file mode 100755$/m);
  });
});

test("ACP truncates oversized untracked text patches without labeling them binary", { skip: process.platform !== "linux" }, async () => {
  await withPinnedCheckout(false, async ({ changes }) => {
    const bound = acpCheckoutChanges(changes, () => {}), registry = new RemoteRegistry();
    try {
      const files = [["large.txt", "x".repeat(256 * 1024 + 1)], ["many-lines.txt", "x\n".repeat(90 * 1024)],
        ["nul.bin", "before\0after"], ["invalid.bin", Buffer.from([0xff])]] as const;
      for (const [path, content] of files) writeFileSync(join(changes.root, path), content);
      bound.register(registry, () => true);
      const read = registry.get("change_file")!;
      const results = [];
      for (const [path] of files) {
        const { patch, truncated } = await read({ comparison: "session", path }) as { patch: string; truncated: boolean };
        results.push({ path, truncated, binary: patch.includes(`Binary files /dev/null and b/${path} differ`) });
      }
      assert.deepEqual(results, [
        { path: "large.txt", truncated: true, binary: false },
        { path: "many-lines.txt", truncated: true, binary: false },
        { path: "nul.bin", truncated: false, binary: true },
        { path: "invalid.bin", truncated: false, binary: true },
      ]);
    } finally { bound.close(); }
  });
});

test("ACP tracked patches do not follow a symlink ancestor swapped in after enumeration", { skip: process.platform !== "linux" }, async () => {
  await withPinnedCheckout(true, async ({ changes, path, outsideText, swapAncestor }) => {
    const { signal } = new AbortController();
    assert.equal(await changes.git(["diff", "--name-status", "-z", changes.base], signal), `M\0${path}\0`);
    const file = { path, status: "M" };
    assert.match(await changes.readPatch(file, signal, "session", changes.base), /\+checkout content/);

    swapAncestor();
    const patch = await changes.readPatch(file, signal, "session", changes.base);
    assert.doesNotMatch(patch, new RegExp(outsideText));
    assert.match(patch, /deleted file mode 100644/);
  });
});
