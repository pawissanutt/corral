import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { probeAcp } from "./probe.ts";

const agent = String.raw`
  const {appendFileSync,writeFileSync} = require('node:fs');
  const {createInterface} = require('node:readline');
  const hold = process.argv[2] === 'hold';
  writeFileSync('pid', String(process.pid));
  writeFileSync('env', JSON.stringify(Object.keys(process.env).filter(key => key.startsWith('CORRAL_'))));
  const mode = {id:'native-mode', name:'\x1b[31mM\u202eode\x1b[0m', type:'select', category:'mode',
    currentValue:'ask', options:[{value:'ask',name:'Ask'}, {value:'build',name:'Build'}], private:'SECRET'};
  createInterface({input: process.stdin}).on('line', line => {
    const frame = JSON.parse(line);
    appendFileSync('methods', frame.method + '\n');
    const reply = result => process.stdout.write(JSON.stringify({jsonrpc:'2.0',id:frame.id,result}) + '\n');
    if (hold) return;
    if (frame.method === 'initialize') {
      reply({protocolVersion:1, authMethods:[{id:'log-in', name:'private auth details'}]});
    } else if (frame.method === 'session/new' && frame.params.cwd === process.cwd() && !frame.params.mcpServers.length) {
      reply({sessionId:'never-exposed', configOptions:[mode]});
    } else if (frame.method === 'session/set_config_option' && frame.params.configId === mode.id && frame.params.value === 'build') {
      reply({configOptions:[{...mode,currentValue:'build'}]});
    } else process.exit(18);
  });
`;

function fixture(mode = "ok") {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), "acp-probe-")));
  const cwd = join(dir, "scratch"), script = join(dir, "agent.cjs"), path = join(dir, "probe.json");
  mkdirSync(cwd, { mode: 0o700 });
  writeFileSync(script, agent);
  writeFileSync(path, JSON.stringify({ version: 1, profile: "configured", harness: "fixture",
    argv: [process.execPath, script, mode], options: { mode: "build" }, cwd }), { mode: 0o600 });
  return { dir, cwd, path };
}

for (const mode of ["ok", "hold", "signal"]) test(`private probe ${mode} does not leave an owned child`, async () => {
  const { dir, cwd, path } = fixture(mode === "ok" ? "ok" : "hold");
  const cli = fileURLToPath(new URL("../cli.ts", import.meta.url));
  const child = spawn(process.execPath, [cli, "acp-probe", "--spec", path], {
    stdio: ["pipe", "pipe", "pipe"], env: { ...process.env, CORRAL_TASK: "secret-task", CORRAL_NEXT_ROOT: "/not-scratch" },
  });
  const exited = once(child, "close");
  let stdout = "", stderr = "";
  child.stdout.on("data", value => { stdout += value; });
  child.stderr.on("data", value => { stderr += value; });
  const abort = AbortSignal.timeout(5_000);
  const terminate = () => { child.stdin.end(); child.kill("SIGTERM"); };
  abort.addEventListener("abort", terminate, { once: true });
  try {
    const methods = join(cwd, "methods");
    if (mode !== "ok") {
      while (!existsSync(methods)) await delay(5, undefined, { signal: abort });
      if (mode === "signal") child.kill("SIGTERM");
      else child.stdin.end();
    }
    assert.deepEqual(await exited, [0, null], stderr);
    assert.equal(stderr, "");
    assert.equal(stdout.trim().split("\n").length, 1);
    assert.deepEqual(JSON.parse(stdout), mode !== "ok" ? { status: "error", reason: "transport_lost" } : {
      status: "ok", settings: { requested: { mode: "build" }, options: [{ id: "native-mode", name: "Mode", category: "mode",
        current_value: "build", values: [{ id: "ask", name: "Ask" }, { id: "build", name: "Build" }] }] },
    });
    assert.equal(readFileSync(join(cwd, "env"), "utf8"), "[]");
    assert.equal(readFileSync(methods, "utf8"), mode !== "ok" ? "initialize\n" : "initialize\nsession/new\nsession/set_config_option\n");
    assert.throws(() => process.kill(Number(readFileSync(join(cwd, "pid"), "utf8")), 0), { code: "ESRCH" });
  } finally {
    abort.removeEventListener("abort", terminate);
    child.stdin.end();
    rmSync(dir, { recursive: true, force: true });
  }
});

test("invalid probe privacy and nonempty scratch never connect", async () => {
  const { dir, cwd, path } = fixture();
  try {
    const signal = new AbortController().signal;
    const connect = () => assert.fail("launch should not occur");
    chmodSync(path, 0o644);
    assert.deepEqual(await probeAcp(path, signal, connect), { status: "error", reason: "invalid_spec" });
    chmodSync(path, 0o600);
    writeFileSync(join(cwd, "existing"), "credentials");
    assert.deepEqual(await probeAcp(path, signal, connect), { status: "error", reason: "invalid_spec" });
  } finally { rmSync(dir, { recursive: true, force: true }); }
});

test("unverified cleanup supersedes otherwise successful private negotiation", async () => {
  const { dir, path } = fixture();
  try {
    const outcome = await probeAcp(path, new AbortController().signal, () => ({
      async request(method) {
        if (method === "initialize") return { protocolVersion: 1 };
        assert.equal(method, "session/new");
        return { sessionId: "secret", modes: { currentModeId: "build", availableModes: [{ id: "build" }] } };
      },
      async notify() { assert.fail("no probe notification"); },
      async close() { throw new Error("private cleanup detail"); },
    }));
    assert.deepEqual(outcome, { status: "error", reason: "cleanup_unconfirmed" });
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
