import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { BridgeRefusal } from "../bridge/protocol.ts";
import { RemoteRegistry } from "../host/remote/registry.ts";
import { acpCheckoutChanges, prepareAcpCheckout } from "./checkout.ts";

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
