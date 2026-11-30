import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { createConnection } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { setTimeout as delay } from "node:timers/promises";

import { BRIDGE_VERSION, SESSION_PART_MAX } from "../bridge/protocol.ts";
import { pruneBuildSession } from "../build/cleanup.ts";
import { loadSession } from "../build/session-store.ts";
import { buildGitDir, buildWriterLease } from "../host/build-writer.ts";
import { runAcpHost } from "./host.ts";
import { ACP_INPUT_MAX_BYTES, ACP_RECORD_NAME, ACP_TRANSCRIPT_NAME, readAcpJournal, type JournalEntry } from "./journal.ts";
import { workerEnvironment } from "./transport.ts";
import type { AcpHostSpec } from "./spec.ts";

// A local ACP fixture: no provider, credentials, or network. The method log
// proves that negative bridge responses don't secretly forward host actions.
const agent = `
  const {appendFileSync,existsSync,readFileSync,writeFileSync} = require('node:fs');
  const {createInterface} = require('node:readline');
  const mode = process.argv[2];
  const launchRecord = process.argv[3];
  if (launchRecord) {
    const saved = JSON.parse(readFileSync(launchRecord, 'utf8'));
    if (saved.harness !== 'acp' || saved.worktree !== process.cwd()) process.exit(86);
  }
  writeFileSync('agent.pid', String(process.pid));
  if (mode === 'exit-on-request') {
    const timer = setInterval(() => { if (existsSync('exit-agent')) { clearInterval(timer); process.exit(1); } }, 10);
  }
  const authority = ['CORRAL_TASK','CORRAL_RUN','CORRAL_ACTOR','CORRAL_FRESH'];
  writeFileSync('authority', JSON.stringify(authority.filter(key => Object.hasOwn(process.env, key))));
  writeFileSync('worker-env', JSON.stringify(Object.fromEntries(Object.entries(process.env).filter(([key]) => key.startsWith('CORRAL_')))));
  const sessionId = 'local-acp-session';
  const write = value => process.stdout.write(JSON.stringify({jsonrpc:'2.0', ...value}) + '\\n');
  const update = update => write({method:'session/update', params:{sessionId, update}});
  const text = text => update({sessionUpdate:'agent_message_chunk',content:{type:'text',text}});
  let active, n = 0, cancelling = false;
  const finish = stopReason => {
    if (!active) return;
    const id = active;
    active = undefined;
    write({id, result:{stopReason}});
  };
  createInterface({input: process.stdin}).on('line', line => {
    const frame = JSON.parse(line);
    appendFileSync('methods', frame.method + '\\n');
    if (mode === 'hold') return;
    if (mode === 'gated-worker' && frame.method === 'initialize') {
      const timer = setInterval(() => {
        if (existsSync('initialize')) { clearInterval(timer); write({id:frame.id, result:{protocolVersion: 1}}); }
      }, 10);
      return;
    }
    if (mode === 'workbench' && frame.id === 'private-question') {
      appendFileSync('decisions', JSON.stringify(frame.result) + '\\n');
      finish('end_turn');
      return;
    }
    if (mode === 'permission' && frame.id === 'private-agent-request') {
      const receipt = readFileSync(${JSON.stringify(ACP_TRANSCRIPT_NAME)}, 'utf8').trim().split('\\n').map(JSON.parse)
        .find(entry => entry.acpPermissionReceipt?.turn === n);
      if (!receipt) process.exit(89);
      appendFileSync('decisions', JSON.stringify(frame.result) + '\\n');
      finish(cancelling ? 'cancelled' : 'end_turn');
      cancelling = false;
      return;
    }
    if (frame.method === 'session/prompt') {
      if (active) process.exit(87);
      active = frame.id;
      n++;
      const prompt = frame.params.prompt[0].text;
      const acknowledged = readFileSync(${JSON.stringify(ACP_TRANSCRIPT_NAME)}, 'utf8').trim().split('\\n').map(JSON.parse);
      const dispatch = acknowledged.find(entry => entry.acpReceipt?.status === 'dispatching' &&
        entry.acpReceipt?.turn === n && (mode !== 'files' ? entry.message?.content?.[0]?.text === prompt
          : prompt.startsWith(entry.message?.content?.[0]?.text + '\\n<attachment a1 ')));
      if (!dispatch || !acknowledged.some(entry => entry.acpReceipt?.cmd_id === dispatch.acpReceipt.cmd_id &&
        entry.acpReceipt?.status === 'accepted')) process.exit(88);
      appendFileSync('prompts', JSON.stringify(prompt) + '\\n');
      appendFileSync('prompt-frames', JSON.stringify(frame.params.prompt) + '\\n');
      if (mode === 'workbench') {
        update({sessionUpdate:'available_commands_update', availableCommands:[{name:'verify',description:'Verify tests',input:{hint:'<target>'}}]});
        update({sessionUpdate:'plan', entries:Array.from({length:100}, (_, i) => ({content:i === 0 ? 'Read code' : 'x'.repeat(500),
          priority:'medium', status:i === 0 ? 'completed' : i === 1 ? 'in_progress' : 'pending'}))});
        update({sessionUpdate:'session_info_update', title:'Inspect code'});
        update({sessionUpdate:'usage_update', used:23, size:512, cost:{amount:0.25,currency:'USD'}});
        write({id:'private-question', method:'elicitation/create', params:{sessionId,mode:'form',message:'Choose a verification',
          requestedSchema:{type:'object',properties:{check:{type:'string',enum:['tests','lint']}},required:['check']}}});
        return;
      }
      if (mode === 'permission') {
        write({id:'private-agent-request', method:'session/request_permission', params:{sessionId,
          toolCall:{toolCallId:'same-tool',title:'Lookup',kind:'execute',rawInput:{command:'pwd # SECRET-PROPOSAL',cwd:'/tmp'}},
          options:[{optionId:'private-allow',kind:'allow_once'}, {optionId:'private-deny',kind:'reject_once'},
            {optionId:'private-always',kind:'allow_always'}]}});
        return;
      }
      text('reply ' + n + ' 🌿');
      update({sessionUpdate:'tool_call',toolCallId:'one',kind:'read',status:'pending',rawInput:'private-ACP-payload'});
      update({sessionUpdate:'tool_call_update',toolCallId:'one',status:'in_progress'});
      update({sessionUpdate:'tool_call_update',toolCallId:'one',status:'completed'});
      if (mode === 'flood') for (let i=0;i<600;i++) text('x');
      if (mode === 'scripted' && n === 2) {
        const timer = setInterval(() => {
          if (existsSync('finish')) { clearInterval(timer); finish('max_tokens'); }
        }, 10);
      }
      return;
    }
    if (frame.method === 'session/cancel') {
      if (mode === 'permission') { cancelling = true; return; }
      const timer = setInterval(() => {
        if (existsSync('confirm')) { clearInterval(timer); finish('cancelled'); }
      }, 10);
      return;
    }
    if (frame.method === 'session/set_mode' && mode === 'options') {
      const timer = setInterval(() => {
        if (!existsSync('option-ack')) return;
        clearInterval(timer);
        update({sessionUpdate:'current_mode_update',currentModeId:frame.params.modeId});
        write({id:frame.id,result:{}});
      }, 10);
      return;
    }
    if (launchRecord && frame.method === 'session/new' && frame.params.cwd !== process.cwd()) process.exit(85);
    const result = frame.method === 'initialize'
      ? {protocolVersion: mode === 'wrong-version' ? 99 : 1, agentCapabilities: {loadSession:mode === 'scripted',
          ...(mode === 'image' || mode === 'files' ? {promptCapabilities:{image:true}} : {})}}
      : {sessionId, modes:{currentModeId:'ask',availableModes:[{id:'ask'}, ...(mode === 'options' ? [{id:'plan',name:'Agent plan'}] : [])]}};
    write({id:frame.id, result});
  });
`;

function fixture(mode = "ready", overrides: Partial<AcpHostSpec> | ((dir: string) => Partial<AcpHostSpec>) = {}) {
  const dir = mkdtempSync(join(realpathSync(tmpdir()), "acp-host-"));
  const path = join(dir, "spec.json");
  const socket = join(dir, "s");
  const pidFile = join(dir, "agent.pid");
  const methods = join(dir, "methods");
  const agentFile = join(dir, "agent.cjs");
  writeFileSync(agentFile, agent);
  writeFileSync(path, JSON.stringify({
    version: 1, sessionId: "acp-test", role: "build", cwd: dir, dir, socket,
    profile: "local-fixture", ...(mode === "permission" ? { harness: "scripted-harness" } : {}),
    argv: [process.execPath, agentFile, mode], options: {},
    interaction: "attended", ...(typeof overrides === "function" ? overrides(dir) : overrides),
  }), { mode: 0o600 });
  return { dir, path, socket, pidFile, methods, prompts: join(dir, "prompts"), remove: () => rmSync(dir, { recursive: true, force: true }) };
}

type Reply = { ok: true; result: Record<string, unknown> } | { ok: false; error: { code: string } };

function request(path: string, command: string, args: Record<string, unknown> = {}, id = "test"): Promise<Reply> {
  return new Promise((resolve, reject) => {
    const socket = createConnection(path);
    const timeout = setTimeout(() => socket.destroy(new Error("bridge request timed out")), 1_000);
    let line = "";
    socket.setEncoding("utf8");
    socket.on("error", reject);
    socket.on("close", () => { clearTimeout(timeout); reject(new Error("bridge disconnected")); });
    socket.on("connect", () => socket.write(JSON.stringify({ version: BRIDGE_VERSION, id, command, args }) + "\n"));
    socket.on("data", chunk => {
      line += chunk;
      const end = line.indexOf("\n");
      if (end === -1) return;
      try { resolve(JSON.parse(line.slice(0, end)) as Reply); }
      catch (error) { reject(error); }
      finally { socket.destroy(); }
    });
  });
}

async function until<T>(read: () => Promise<T | undefined>): Promise<T> {
  const deadline = Date.now() + 5_000;
  do {
    const value = await read();
    if (value !== undefined) return value;
    await delay(20);
  } while (Date.now() < deadline);
  throw new Error("fixture did not reach its expected state");
}

function start(f: ReturnType<typeof fixture>) {
  return runAcpHost(f.path).then(() => ({ error: undefined }), error => ({ error }));
}

function checkoutFixture() {
  const root = mkdtempSync(join(realpathSync(tmpdir()), "acp-checkout-"));
  const repo = join(root, "repo");
  const agentPath = join(root, "fixture.cjs");
  mkdirSync(repo);
  writeFileSync(agentPath, agent);
  const git = (...args: string[]) => execFileSync("git", ["-C", repo, ...args], { encoding: "utf8" }).trimEnd();
  git("init", "-q", "-b", "main");
  git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "commit", "--allow-empty", "-qm", "base");
  const base = git("rev-parse", "HEAD");
  const make = (suffix: string, role: "build" | "code", mode = "ready", here = role === "code", name?: string) => {
    const id = `B-${suffix}`;
    const instance = `test-instance-${suffix}`;
    const dir = join(root, "build", id);
    const path = join(dir, "spec.json");
    const socket = join(dir, "s");
    const recordPath = join(dir, "session.json");
    const expectedCwd = here ? repo : join(repo, ".worktrees", `build-${name ?? suffix}`);
    mkdirSync(dir, { recursive: true, mode: 0o700 });
    writeFileSync(path, JSON.stringify({ version: 1, sessionId: id, role, cwd: repo, dir, socket,
      profile: "fake", argv: [process.execPath, agentPath, mode, recordPath], options: {}, interaction: "attended",
      checkout: { workspace: root, project: "test", name, here }, instanceId: instance }), { mode: 0o600 });
    return { path, socket, recordPath, id, instance, expectedCwd, pidFile: join(expectedCwd, "agent.pid"),
      record: () => loadSession(root, id), journal: () => JSON.parse(readFileSync(join(dir, ACP_RECORD_NAME), "utf8")) };
  };
  return { repo, root, base, make, git, remove: () => rmSync(root, { recursive: true, force: true }) };
}

async function readyHost(socket: string) {
  return until(async () => {
    const reply = await request(socket, "hello").catch(() => undefined);
    return reply?.ok ? reply.result : undefined;
  });
}

function assertReaped(path: string): void {
  const pid = Number(readFileSync(path, "utf8"));
  assert.ok(Number.isInteger(pid) && pid > 1);
  assert.throws(() => process.kill(pid, 0), { code: "ESRCH" });
}

test("managed ACP Build isolates by default; Code and explicit Build here use the selected project", async () => {
  for (const [suffix, role, here] of [["isolated", "build", false], ["direct", "code", true], ["here", "build", true]] as const) {
    const f = checkoutFixture();
    try {
      const launch = f.make(suffix, role, "ready", here);
      const running = runAcpHost(launch.path);
      void running.catch(() => {});
      try {
        const hello = await readyHost(launch.socket);
        assert.equal(hello.cwd, launch.expectedCwd);
        assert.equal(hello.instance_id, launch.instance);
        assert.equal(hello.generation, launch.instance);
        const record = launch.record();
        assert.equal(record.worktree, launch.expectedCwd);
        assert.equal(record.cwd, launch.expectedCwd);
        assert.equal(record.base, f.base);
        assert.equal(record.branch, here ? "main" : `build/${suffix}`);
        assert.equal(record.here, here);
        assert.equal(record.trustedCode, role === "code" ? true : undefined);
        assert.equal(record.harness, "acp");
        assert.equal(record.harnessProfile, "fake");
        assert.equal(record.route, undefined);
        assert.equal(record.project, "test");
        assert.equal(record.pid, process.pid);
        assert.equal(launch.journal().cwd, launch.expectedCwd);
        assert.equal(f.git("branch", "--show-current"), "main");
        assert.equal(lstatSync(launch.recordPath).mode & 0o777, 0o600);
        assert.throws(() => buildWriterLease(record.worktree), /active or unverified writer/);
        assert.match((await pruneBuildSession(f.root, launch.id, false)).kept ?? "", /writer release/);
      } finally {
        await request(launch.socket, "shutdown").catch(() => {});
        await running;
      }
      assertReaped(launch.pidFile);
      assert.equal(launch.journal().status, "stopped");
      assert.throws(() => buildWriterLease(launch.expectedCwd), /active or unverified writer/);
      assert.ok(existsSync(launch.recordPath));
      assert.equal(f.git("worktree", "list", "--porcelain").split("\n\n").length, here ? 1 : 2);
    } finally { f.remove(); }
  }
});

test("managed ACP startup failure retains its checkout; refuses collisions, replay, and aliased worktrees", async () => {
  const f = checkoutFixture();
  try {
    const launch = f.make("failed", "build", "wrong-version");
    await assert.rejects(runAcpHost(launch.path), /ACP protocol v1 required/);
    const saved = readFileSync(launch.recordPath, "utf8");
    assertReaped(launch.pidFile);
    assert.equal(launch.journal().status, "stopped");
    assert.equal(launch.record().base, f.base);
    assert.equal(f.git("rev-parse", "build/failed"), f.base);
    assert.ok(!existsSync(launch.socket));

    const collision = f.make("collision", "build", "ready", false, "failed");
    await assert.rejects(runAcpHost(collision.path), /ACP checkout already exists/);
    assert.ok(!existsSync(collision.recordPath));
    await assert.rejects(runAcpHost(launch.path), /ACP checkout already exists/);
    assert.equal(readFileSync(launch.recordPath, "utf8"), saved);
    assert.match((await pruneBuildSession(f.root, launch.id, false)).kept ?? "", /writer release/);

    assert.throws(() => buildWriterLease(launch.expectedCwd), /active or unverified writer/);
  } finally { f.remove(); }

  const aliased = checkoutFixture();
  try {
    const alias = aliased.make("alias", "build");
    const outside = join(aliased.root, "outside");
    mkdirSync(outside);
    symlinkSync(outside, join(aliased.repo, ".worktrees"));
    await assert.rejects(runAcpHost(alias.path), /ACP checkout is not the approved Git checkout/);
    assert.ok(!existsSync(join(outside, "build-alias")));
    assert.ok(!existsSync(alias.recordPath));
  } finally { aliased.remove(); }
});

test("managed ACP retains the planned checkout record when Git fails after creating it", async () => {
  const f = checkoutFixture();
  try {
    const launch = f.make("hookfailure", "build");
    const hooks = join(f.root, "hooks");
    mkdirSync(hooks);
    writeFileSync(join(hooks, "post-checkout"), "#!/bin/sh\nexit 1\n", { mode: 0o700 });
    f.git("config", "core.hooksPath", hooks);
    await assert.rejects(runAcpHost(launch.path), /could not prepare ACP checkout/);
    assert.equal(launch.record().base, f.base);
    assert.equal(launch.record().worktree, launch.expectedCwd);
    assert.ok(!existsSync(launch.pidFile));
    assert.match((await pruneBuildSession(f.root, launch.id, false)).kept ?? "", /writer release/);
  } finally { f.remove(); }
});

test("managed ACP missing executable retains the record but clears a provably unused checkout fence", async () => {
  const f = checkoutFixture();
  try {
    const failed = f.make("noexe", "code");
    const spec = JSON.parse(readFileSync(failed.path, "utf8"));
    spec.argv = ["./no-agent-executable"];
    writeFileSync(failed.path, JSON.stringify(spec));
    await assert.rejects(runAcpHost(failed.path), { message: "ACP agent executable not found or not executable" });
    assert.equal(failed.record().cwd, f.repo);
    assert.equal(failed.journal().status, "stopped");
    assert.ok(!existsSync(failed.pidFile));
    buildWriterLease(f.repo).close();
  } finally { f.remove(); }
});

test("managed ACP Code checks task checkout ownership and refuses direct task enrollment", async () => {
  const f = checkoutFixture();
  try {
    const task = join(f.repo, ".worktrees", "T-1");
    f.git("worktree", "add", "-b", "task/test", task);
    const lock = join(f.root, "task-writer.lock");
    writeFileSync(lock, "", { mode: 0o600 });
    const st = lstatSync(lock, { bigint: true });
    const receipt = JSON.stringify({ lock, lockDevice: st.dev.toString(), lockInode: st.ino.toString() });
    const corral = join(f.root, "fake-corral");
    writeFileSync(corral, `#!/bin/sh\nprintf '%s\\n' '${receipt}'\n`, { mode: 0o700 });
    const launch = f.make("task", "code");
    const spec = JSON.parse(readFileSync(launch.path, "utf8"));
    spec.cwd = task;
    spec.checkout.corral = corral;
    writeFileSync(launch.path, JSON.stringify(spec));
    await assert.rejects(runAcpHost(launch.path), /ACP task checkout launches are not supported/);
    assert.ok(!existsSync(launch.recordPath));
    assert.ok(!existsSync(join(task, "agent.pid")));
  } finally { f.remove(); }
});

test("managed ACP Code excludes legacy shared writers and keeps uncertainty fenced after loss", async () => {
  const f = checkoutFixture();
  try {
    const launch = f.make("lost", "code", "exit-on-request");
    const pi = buildWriterLease(f.repo);
    try {
      await assert.rejects(runAcpHost(launch.path), /active or unverified writer/);
      assert.ok(!existsSync(launch.recordPath));
      assert.ok(!existsSync(launch.pidFile));
    } finally { pi.close(); }
    const running = runAcpHost(launch.path);
    void running.catch(() => {});
    try {
      await readyHost(launch.socket);
      const marker = join(buildGitDir(f.repo), "corral-acp-writer");
      const receipt = readFileSync(marker, "utf8");
      const second = f.make("second", "build", "ready", true);
      await assert.rejects(runAcpHost(second.path), /active or unverified writer/);
      assert.ok(!existsSync(second.recordPath));
      writeFileSync(join(f.repo, "exit-agent"), "");
      await assert.rejects(running, /ACP subprocess or session lost/);
      assert.equal(launch.journal().status, "lost");
      assert.equal(readFileSync(marker, "utf8"), receipt);
      assert.throws(() => buildWriterLease(f.repo), /active or unverified writer/);
      await assert.rejects(runAcpHost(second.path), /active or unverified writer/);
      assert.ok(!existsSync(second.recordPath));
    } finally {
      await request(launch.socket, "shutdown").catch(() => {});
      await running.catch(() => {});
    }
  } finally { f.remove(); }
});

test("ACP bridge identifies an independent session, refuses unsupported authority, and stops its child", { timeout: 10_000 }, async () => {
  const f = fixture();
  const finished = start(f);
  try {
    const hello = await until(async () => {
      const reply = await request(f.socket, "hello").catch(() => undefined);
      return reply?.ok ? reply.result : undefined;
    });
    assert.equal(lstatSync(f.socket).mode & 0o777, 0o600);
    assert.equal(hello.protocol, BRIDGE_VERSION);
    assert.equal(hello.harness, "acp");
    assert.equal(hello.session_id, "acp-test");
    assert.equal(hello.role, "build");
    assert.equal(hello.pid, process.pid);
    assert.ok(!Object.hasOwn(hello, "session_file"));
    assert.deepEqual(hello.capabilities, { input: true, cards: true, acp_option: true, cancel: true, shutdown: true,
      durable_replay: false, commands: true, plan: true, changes: false, questions: true, text_attachment: true });
    assert.deepEqual(hello.acp, { load_session: false, options: { mode: "ask" } });

    const submit = await request(f.socket, "submit_input", { text: "do not forward", origin: "auto" });
    assert.ok(submit.ok);
    assert.equal(submit.result.disposition, "rejected");
    const auto = await request(f.socket, "submit_automation_v2", { text: "do not forward", origin: "auto" });
    assert.ok(auto.ok);
    assert.equal(auto.result.disposition, "rejected");
    const cancel = await request(f.socket, "cancel");
    assert.ok(cancel.ok);
    assert.equal(cancel.result.cancelled, false);
    const model = await request(f.socket, "set_model", { model: "do-not-forward" });
    assert.ok(!model.ok);
    assert.equal(model.error.code, "acp_unavailable");

    const history = await request(f.socket, "events_since", { seq: 0 });
    assert.ok(history.ok);
    assert.ok(Array.isArray(history.result.events));
    const [ready] = history.result.events;
    assert.equal(ready.kind, "ready");
    assert.equal(ready.instance_id, hello.instance_id);

    const stop = await request(f.socket, "shutdown");
    assert.ok(stop.ok);
    assert.deepEqual(stop.result, { shutting_down: true });
    assert.equal((await finished).error, undefined);
    assertReaped(f.pidFile);
    assert.equal(existsSync(f.socket), false);
    assert.equal(readFileSync(f.methods, "utf8"), "initialize\nsession/new\n");
  } finally {
    await request(f.socket, "shutdown").catch(() => {});
    await finished;
    f.remove();
  }
});

test("ACP shutdown during negotiation reaps the child without marking it ready", { timeout: 10_000 }, async () => {
  const f = fixture("hold");
  const finished = start(f);
  try {
    await until(async () => existsSync(f.methods) ? true : undefined);
    const hello = await request(f.socket, "hello");
    assert.ok(!hello.ok);
    assert.equal(hello.error.code, "starting");
    const state = await request(f.socket, "get_state");
    assert.ok(state.ok);
    assert.equal(state.result.status, "starting");
    const stop = await request(f.socket, "shutdown");
    assert.ok(stop.ok);
    assert.equal((await finished).error, undefined);
    assertReaped(f.pidFile);
    assert.equal(existsSync(f.socket), false);
  } finally {
    await request(f.socket, "shutdown").catch(() => {});
    await finished;
    f.remove();
  }
});

test("ACP host handles SIGTERM with reaping and strips inherited task authority", { timeout: 10_000 }, async () => {
  const f = fixture();
  const program = `const {runAcpHost} = await import(${JSON.stringify(import.meta.resolve("./host.ts"))});
    await runAcpHost(${JSON.stringify(f.path)});`;
  const host = spawn(process.execPath, ["--eval", program], {
    stdio: "ignore",
    env: { ...process.env, CORRAL_TASK: "T-1", CORRAL_RUN: "R1", CORRAL_ACTOR: "reviewer", CORRAL_FRESH: "1" },
  });
  const finished = new Promise<number | null>((resolve) => {
    host.once("exit", resolve);
    host.once("error", () => resolve(null));
  });
  try {
    await until(async () => {
      const reply = await request(f.socket, "hello").catch(() => undefined);
      return reply?.ok ? reply.result : undefined;
    });
    assert.deepEqual(JSON.parse(readFileSync(join(f.dir, "authority"), "utf8")), []);
    assert.equal(host.kill("SIGTERM"), true);
    assert.equal(await finished, 0);
    assertReaped(f.pidFile);
    assert.equal(existsSync(f.socket), false);
  } finally {
    if (host.exitCode === null && host.signalCode === null) host.kill("SIGTERM");
    await finished;
    f.remove();
  }
});

test("ACP negotiation failure reaps the child and removes the socket", { timeout: 10_000 }, async () => {
  const f = fixture("wrong-version");
  try {
    await assert.rejects(runAcpHost(f.path), /ACP protocol v1 required|ACP subprocess or session lost/);
    assertReaped(f.pidFile);
    assert.equal(existsSync(f.socket), false);
  } finally { f.remove(); }
});

test("ACP host refuses a missing worker binding or a preexisting socket path", async () => {
  const worker = fixture("ready", { role: "worker" });
  const occupied = fixture();
  try {
    await assert.rejects(runAcpHost(worker.path), /invalid ACP host specification/);
    assert.equal(existsSync(worker.pidFile), false);
    assert.equal(existsSync(worker.socket), false);

    writeFileSync(occupied.socket, "not this host's socket");
    await assert.rejects(runAcpHost(occupied.path), /could not reserve private ACP socket/);
    assert.equal(readFileSync(occupied.socket, "utf8"), "not this host's socket");
    assert.equal(existsSync(occupied.pidFile), false);
  } finally {
    occupied.remove();
    worker.remove();
  }
});

async function result(socket: string, command: string, args: Record<string, unknown> = {}, id?: string) {
  const response = await request(socket, command, args, id);
  assert.ok(response.ok, JSON.stringify(response));
  return response.result;
}

const send = (socket: string, input_id: string, text: string, busy_policy = "steer", requestId?: string) =>
  result(socket, "submit_input", { origin: "owner", input_id, text, busy_policy }, requestId);
const ready = (socket: string) => until(() => result(socket, "hello").catch(() => undefined));
const pageEvents = (reply: Record<string, unknown>) => reply.events as Record<string, unknown>[];
function entries(dir: string): JournalEntry[] {
  const contents = readFileSync(join(dir, ACP_TRANSCRIPT_NAME), "utf8");
  return contents.slice(0, contents.lastIndexOf("\n") + 1).trim().split("\n").filter(Boolean).map(line => JSON.parse(line));
}
const can = (state: Record<string, unknown>, id: string) =>
  (state.can as { id: string; unavailable?: string }[]).find(item => item.id === id);

test("ACP durably acknowledges, dedups, withdraws follow-ups, streams, and separates cancel from stop", { timeout: 12_000 }, async () => {
  const f = fixture("scripted");
  const finished = start(f);
  try {
    const hello = await ready(f.socket);
    assert.deepEqual(hello.acp, { load_session: true, options: { mode: "ask" } });
    const idle = await result(f.socket, "get_state");
    assert.equal(idle.turn, 0);
    assert.equal(idle.open, false);
    assert.deepEqual(idle.usage, { reported: false, tokens: 0, context_tokens: 0, context_window: 0, cost_partial: true });
    assert.equal(can(idle, "send")?.unavailable, undefined);
    assert.match(can(idle, "resume")?.unavailable ?? "", /writer release/);
    assert.ok(can(idle, "attachments")?.unavailable);

    assert.deepEqual(await send(f.socket, "cmd-a", "first", "steer", "request-a"),
      { request_id: "request-a", input: "cmd-a", disposition: "started", turn: 1 });
    assert.equal((await send(f.socket, "cmd-a", "first", "steer", "request-retry")).turn, 1);
    assert.equal((await send(f.socket, "cmd-a", "changed")).reason, "input_id_conflict");
    assert.match(String((await send(f.socket, "cmd-busy", "not steered")).reason), /cannot steer/);
    assert.equal((await send(f.socket, "cmd-b", "withdraw me", "follow_up")).disposition, "queued");
    assert.equal((await send(f.socket, "cmd-c", "run next", "follow_up")).disposition, "queued");
    assert.equal((await send(f.socket, "cmd-c", "run next", "follow_up")).disposition, "queued");
    const state = await result(f.socket, "get_state");
    assert.equal(state.open, true);
    assert.ok(can(state, "send")?.unavailable);
    assert.equal(can(state, "follow_up")?.unavailable, undefined);
    assert.equal(state.queue_total, 2);
    assert.deepEqual(await result(f.socket, "queue_withdraw", { key: "cmd-b" }),
      { outcome: "withdrawn", item: "cmd-b", text: "withdraw me" });
    assert.equal((await send(f.socket, "cmd-b", "withdraw me", "follow_up")).reason, "input was withdrawn");

    const live = await until(async () => {
      const page = await result(f.socket, "live_since", { seq: 0 });
      return pageEvents(page).some(event => event.kind === "live_tool" && event.state === "ended") ? page : undefined;
    });
    const events = pageEvents(live);
    const text = events.find(event => event.kind === "live_text");
    assert.equal(text?.text, "reply 1 🌿");
    const anchor = events.find(event => (event.journal as { message?: number } | undefined)?.message === text?.message);
    const projectedId = (anchor?.journal as { entry_id?: string } | undefined)?.entry_id;
    assert.ok(projectedId && entries(f.dir).some(entry => entry.id === projectedId));
    const tools = events.filter(event => event.kind === "live_tool");
    assert.deepEqual(tools.map(event => event.state), ["started", "updated", "updated", "ended"]);
    assert.ok(tools.every(event => event.call === tools[0]?.call && event.tool === "acp_read"));
    assert.ok(entries(f.dir).some(entry => entry.message?.toolCallId === tools[0]?.call));
    // The owner's private transcript and live page carry the tool input, as for Pi.
    assert.match(String(tools[0]?.args), /private-ACP-payload/);
    const call = entries(f.dir).flatMap(entry => entry.message?.content ?? []).find(part => part.type === "toolCall");
    assert.deepEqual(call?.type === "toolCall" && call.arguments, { kind: "read", input: "private-ACP-payload" });
    assert.deepEqual(pageEvents(await result(f.socket, "live_since", { seq: 0 })), events);
    assert.equal((await result(f.socket, "cancel", { turn: 2 })).reason, "stale ACP turn");
    const cancel = await result(f.socket, "cancel", { turn: 1 }, "cancel-a");
    assert.equal(cancel.request_id, "cancel-a");
    assert.equal(cancel.cancelled, false);
    assert.equal(cancel.requested, true);
    const cancelling = await result(f.socket, "get_state");
    assert.equal(cancelling.turn, 1);
    assert.equal(cancelling.open, true);
    assert.deepEqual(JSON.parse(readFileSync(f.prompts, "utf8")), "first");

    writeFileSync(join(f.dir, "confirm"), "");
    await until(async () => (await result(f.socket, "get_state")).turn === 2 ? true : undefined);
    writeFileSync(join(f.dir, "finish"), "");
    await until(async () => (await result(f.socket, "get_state")).open === false ? true : undefined);
    assert.equal(readFileSync(f.prompts, "utf8"), '"first"\n"run next"\n');
    const tail = pageEvents(await result(f.socket, "live_since", { seq: live.last }));
    assert.deepEqual(tail.filter(event => event.kind === "live_turn" && event.state === "ended")
      .map(event => [event.turn, event.aborted, event.stop_reason]), [[1, true, "cancelled"], [2, false, "max_tokens"]]);
    assert.equal((await send(f.socket, "cmd-c", "run next")).turn, 2);
    assert.equal((await result(f.socket, "shutdown")).shutting_down, true);
    assert.equal((await finished).error, undefined);
    assertReaped(f.pidFile);
    const retained = readAcpJournal(f.dir);
    assert.equal(retained.record.status, "stopped");
    assert.equal(retained.record.generation, hello.instance_id);
    assert.equal(retained.record.agent_session_id, "local-acp-session");
    assert.equal(retained.record.load_session, true);
    if (process.platform === "linux") {
      const pid = Number(readFileSync(f.pidFile, "utf8"));
      assert.equal(retained.record.agent?.pid, pid);
      assert.equal(retained.record.agent?.pgid, pid);
      assert.match(retained.record.agent?.start ?? "", /^\d+$/);
    }
    assert.deepEqual([...retained.receipts].map(([id, item]) => [id, item.status, item.turn]), [
      ["cmd-a", "interrupted", 1], ["cmd-b", "withdrawn", undefined], ["cmd-c", "completed", 2],
    ]);
    assert.equal(readFileSync(f.methods, "utf8"), "initialize\nsession/new\nsession/prompt\nsession/cancel\nsession/prompt\n");
  } finally {
    await request(f.socket, "shutdown").catch(() => {});
    await finished;
    f.remove();
  }
});

test("ACP Build sends verified owner images to an agent that advertises image prompts", { timeout: 10_000 }, async () => {
  const f = fixture("image");
  const finished = start(f);
  try {
    await ready(f.socket);
    assert.equal(can(await result(f.socket, "get_state"), "attachments")?.unavailable, undefined);
    const png = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==", "base64");
    const sha256 = createHash("sha256").update(png).digest("hex");
    mkdirSync(join(f.dir, "runtime", "attachments"), { recursive: true, mode: 0o700 });
    writeFileSync(join(f.dir, "runtime", "attachments", sha256), png, { mode: 0o600 });
    const attachments = [{ id: "a1", kind: "image", name: "dot.png", media_type: "image/png", bytes: png.length, sha256 }];
    const sent = await result(f.socket, "submit_input",
      { origin: "owner", input_id: "cmd-image", text: "look", busy_policy: "steer", attachments });
    assert.equal(sent.disposition, "started");
    const frames = await until(async () => existsSync(join(f.dir, "prompt-frames")) ? readFileSync(join(f.dir, "prompt-frames"), "utf8") : undefined);
    const prompt = JSON.parse(frames.trim().split("\n")[0]!) as { type: string; mimeType?: string; data?: string }[];
    assert.deepEqual(prompt.map(block => block.type), ["text", "image"]);
    assert.equal(prompt[1]?.mimeType, "image/png");
    assert.equal(prompt[1]?.data, png.toString("base64"));
    const user = entries(f.dir).find(entry => entry.message?.corralRequestId === "cmd-image");
    const text = user?.message?.content[0];
    assert.match(text?.type === "text" ? text.text : "", /^look\n\n\[Untrusted attachments[^\n]*\na1 image "dot\.png" .*\(attached image 1\)$/);
    // Queue Edit could not restage images, so follow-ups stay text-only.
    const queued = await result(f.socket, "submit_input",
      { origin: "owner", input_id: "cmd-image-2", text: "again", busy_policy: "follow_up", attachments });
    assert.match(String(queued.reason), /follow-ups are text only/);
    assert.match(can(await result(f.socket, "get_state"), "attachments")?.unavailable ?? "", /follow-ups are text only/);
  } finally {
    await request(f.socket, "shutdown").catch(() => {});
    await finished;
    f.remove();
  }
});

test("ACP shutdown interrupts an active turn without sending session/cancel or starting queued input", { timeout: 10_000 }, async () => {
  const f = fixture();
  const finished = start(f);
  try {
    await ready(f.socket);
    assert.equal((await send(f.socket, "cmd-active", "start")).disposition, "started");
    await until(async () => existsSync(f.prompts) ? true : undefined);
    assert.equal((await send(f.socket, "cmd-queue", "do not start", "follow_up")).disposition, "queued");
    assert.equal((await result(f.socket, "shutdown")).shutting_down, true);
    assert.equal((await finished).error, undefined);
    assertReaped(f.pidFile);
    const { record, receipts } = readAcpJournal(f.dir);
    assert.equal(record.status, "stopped");
    assert.equal(receipts.get("cmd-active")?.status, "delivery_unknown");
    assert.equal(receipts.get("cmd-queue")?.status, "interrupted");
    assert.equal(readFileSync(f.methods, "utf8"), "initialize\nsession/new\nsession/prompt\n");
  } finally {
    await request(f.socket, "shutdown").catch(() => {});
    await finished;
    f.remove();
  }
});

test("ACP ring gaps resync to durable entries and host loss never replays active or queued input", { timeout: 12_000 }, async () => {
  const f = fixture("flood");
  const finished = start(f);
  try {
    await ready(f.socket);
    assert.equal((await send(f.socket, "cmd-active", "start")).disposition, "started");
    const gap = await until(async () => {
      const page = await result(f.socket, "live_since", { seq: 0 }).catch(() => undefined);
      return page?.gap ? page : undefined;
    });
    assert.equal((gap.gap as { reconcile: boolean }).reconcile, true);
    assert.equal((gap.state as { open: boolean }).open, true);
    const anchor = (gap.open as { journal: { entry_id: string } }).journal.entry_id;
    assert.ok(entries(f.dir).some(entry => entry.id === anchor));
    assert.ok(pageEvents(gap).length <= 32);
    for (let n = 0; n < 8; n++) assert.equal((await send(f.socket, `cmd-queue-${n}`, `pending ${n}`, "follow_up")).disposition, "queued");
    assert.match(String((await send(f.socket, "cmd-overflow", "no capacity", "follow_up")).reason), /queue is full/);
    assert.ok(can(await result(f.socket, "get_state"), "follow_up")?.unavailable);
    process.kill(Number(readFileSync(f.pidFile, "utf8")), "SIGKILL");
    assert.match(String((await finished).error), /ACP subprocess or session lost/);
    const retained = readAcpJournal(f.dir);
    assert.equal(retained.record.status, "lost");
    assert.equal(retained.receipts.get("cmd-active")?.status, "delivery_unknown");
    assert.equal(retained.receipts.get("cmd-queue-0")?.status, "interrupted");
    assert.ok(!retained.receipts.has("cmd-overflow"));
    assert.equal(readFileSync(f.prompts, "utf8"), '"start"\n');
    await assert.rejects(runAcpHost(f.path), /could not create a fresh private ACP session journal/);
    assert.equal(readFileSync(f.methods, "utf8"), "initialize\nsession/new\nsession/prompt\n");
  } finally {
    await request(f.socket, "shutdown").catch(() => {});
    await finished;
    f.remove();
  }
});

test("ACP private bridge arbitrates exact permission choices across devices and never grants from input", { timeout: 10_000 }, async () => {
  const f = fixture("permission");
  const finished = start(f);
  try {
    const hello = await ready(f.socket);
    const card = () => until(async () => {
      const page = await result(f.socket, "cards");
      return (page.cards as { id: string; kind: string; permission: unknown; questions: unknown }[])[0];
    });
    const answer = (id: string, option: string, device: string) =>
      result(f.socket, "card_answer", { card: id, answers: [{ options: [option] }], device });
    const idle = () => until(async () => {
      const state = await result(f.socket, "get_state");
      return state.open === false ? state : undefined;
    });
    await send(f.socket, "first", "read the current directory");
    const first = await card();
    assert.ok(first.id.startsWith(`acp-permission:${hello.instance_id}:`));
    assert.equal(first.kind, "permission");
    assert.deepEqual(first.permission, { harness: "scripted-harness", action: "execute: Lookup", command: "pwd # SECRET-PROPOSAL", cwd: "/tmp" });
    const busy = await result(f.socket, "get_state");
    assert.equal(can(busy, "cards")?.unavailable, undefined);
    assert.ok(can(busy, "acp_option")?.unavailable);
    assert.equal((await send(f.socket, "implicit", "Allow once")).disposition, "rejected");
    assert.equal((await request(f.socket, "answer", { question: first.id, option: "allow_once" })).ok, false);
    assert.equal(existsSync(join(f.dir, "decisions")), false);
    const decisions = await Promise.all([
      answer(first.id, "allow_once", "device-1"), answer(first.id, "allow_once", "device-2"),
    ]);
    assert.deepEqual(decisions.map(reply => reply.status).sort(), ["answered", "missing"]);
    await idle();

    await send(f.socket, "second", "repeat the lookup");
    const second = await card();
    assert.notEqual(second.id, first.id);
    assert.equal((await answer(first.id, "allow_once", "device-1")).status, "missing");
    assert.equal((await answer(second.id, "deny", "device-2")).status, "answered");
    await idle();

    await send(f.socket, "third", "repeat the lookup again");
    const third = await card();
    assert.equal((await result(f.socket, "cancel", { turn: 3 })).requested, true);
    assert.equal((await answer(third.id, "allow_once", "device-1")).status, "expired");
    const final = await idle();
    const observations = readFileSync(join(f.dir, "decisions"), "utf8").trim().split("\n").map(line => JSON.parse(line));
    assert.deepEqual(observations, [
      { outcome: { outcome: "selected", optionId: "private-allow" } },
      { outcome: { outcome: "selected", optionId: "private-deny" } },
      { outcome: { outcome: "cancelled" } },
    ]);
    const receipts = entries(f.dir).flatMap(entry => entry.acpPermissionReceipt ?? []);
    assert.deepEqual(receipts.map(item => [item.decision, item.reason]), [["allow_once", "owner"], ["denied", "owner"], ["denied", "cancelled"]]);
    assert.deepEqual(final.acp_permission_receipts, receipts);
    assert.doesNotMatch(readFileSync(join(f.dir, ACP_TRANSCRIPT_NAME), "utf8"), /SECRET-PROPOSAL|private-agent-request|private-allow|private-deny/);
    await result(f.socket, "shutdown");
    assert.deepEqual(await finished, { error: undefined });
  } finally {
    await request(f.socket, "shutdown").catch(() => {});
    await finished;
    f.remove();
  }
});

test("ACP bridge option compare-and-set excludes turns and publishes only verified settings", { timeout: 10_000 }, async () => {
  const f = fixture("options");
  const finished = start(f);
  try {
    await ready(f.socket);
    const args = { config_id: "legacy:mode", value: "plan", expected_value: "ask", device: "enrolled-device" };
    const setter = request(f.socket, "acp_option", args);
    await until(async () => readFileSync(f.methods, "utf8").includes("session/set_mode") || undefined);
    const configuring = await result(f.socket, "get_state");
    assert.ok(can(configuring, "acp_option")?.unavailable);
    assert.ok(can(configuring, "send")?.unavailable);
    assert.equal((await send(f.socket, "concurrent", "must not be dispatched")).disposition, "rejected");
    const busy = await request(f.socket, "acp_option", args);
    assert.ok(!busy.ok);
    assert.equal(busy.error.code, "option_busy");
    writeFileSync(join(f.dir, "option-ack"), "");
    const accepted = await setter;
    assert.ok(accepted.ok);
    assert.deepEqual((await result(f.socket, "get_state")).acp, accepted.result);
    assert.deepEqual(accepted.result, { requested: {}, options: [{ id: "legacy:mode", name: "Mode", category: "mode", current_value: "plan",
      values: [{ id: "ask", name: "ask" }, { id: "plan", name: "Agent plan" }] }] });
    const stale = await request(f.socket, "acp_option", args);
    assert.ok(!stale.ok);
    assert.equal(stale.error.code, "option_stale");
    assert.ok(!readFileSync(f.methods, "utf8").includes("session/prompt"));
    assert.deepEqual(entries(f.dir).flatMap(entry => entry.acpOptionReceipt ?? []), [{ actor: "enrolled-device", config_id: "legacy:mode", old_value: "ask", new_value: "plan" }]);
    await result(f.socket, "shutdown");
    assert.deepEqual(await finished, { error: undefined });
  } finally {
    await request(f.socket, "shutdown").catch(() => {});
    await finished;
    f.remove();
  }
});

test("an older ACP spec with unknown harness is deny-only and peer loss expires the card", { timeout: 10_000 }, async () => {
  const f = fixture("permission", { harness: undefined });
  const finished = start(f);
  try {
    await ready(f.socket);
    await send(f.socket, "held", "request a lookup");
    const card = await until(async () => ((await result(f.socket, "cards")).cards as {
      id: string; body_more: boolean; permission: { harness: string }; questions: { options: { id: string }[] }[];
    }[])[0]);
    assert.equal(card.permission.harness, "Unknown ACP harness");
    assert.equal(card.body_more, true);
    assert.deepEqual(card.questions[0]!.options.map(option => option.id), ["deny"]);
    const refused = await request(f.socket, "card_answer", { card: card.id, answers: [{ options: ["allow_once"] }] });
    assert.ok(!refused.ok);
    assert.equal(refused.error.code, "invalid_card_answer");
    process.kill(Number(readFileSync(f.pidFile, "utf8")), "SIGKILL");
    const stopped = await finished;
    assert.match(String(stopped.error), /subprocess or session lost/);
    const receipt = entries(f.dir).find(entry => entry.acpPermissionReceipt)?.acpPermissionReceipt;
    assert.equal(receipt?.card_id, card.id);
    assert.equal(receipt?.decision, "expired");
    assert.equal(receipt?.reason, "agent_lost");
    assert.equal(existsSync(join(f.dir, "decisions")), false);
  } finally {
    await request(f.socket, "shutdown").catch(() => {});
    await finished;
    f.remove();
  }
});

const workerInitialText = "Generated task and exact criteria 🌿";
function workerFixture(mode: string, interaction: AcpHostSpec["interaction"] = "attended") {
  const instanceId = "worker-instance", activationToken = "a".repeat(64), run = "run-1", task = "T-1";
  const initialSha256 = createHash("sha256").update(workerInitialText).digest("hex");
  const f = fixture(mode, root => ({ role: "worker", interaction, instanceId, activationToken,
    harness: "local-fixture", binding: { task, run, root, actor: "agent", initialSha256 } }));
  const id = `initial:${run}`;
  const keys = { input_id: id, instance_id: instanceId, activation_token: activationToken };
  const args = { ...keys, text: workerInitialText };
  const launch = (override: NodeJS.ProcessEnv = {}) => {
    // Model the launcher clearing inherited bindings. The host snapshots and
    // validates its environment synchronously before opening the bridge.
    const env = { CORRAL_TASK: task, CORRAL_RUN: run, CORRAL_NEXT_ROOT: f.dir, CORRAL_ACTOR: "agent",
      CORRAL_FRESH: "1", CORRAL_FAKE_OWNER_SOCKET: "never-forward", ...override };
    const previous = Object.fromEntries(Object.keys(env).map(key => [key, process.env[key]]));
    for (const [key, value] of Object.entries(env)) {
      if (value === undefined) delete process.env[key];
      else process.env[key] = value;
    }
    try { return start(f); }
    finally {
      for (const [key, value] of Object.entries(previous)) {
        if (value === undefined) delete process.env[key];
        else process.env[key] = value;
      }
    }
  };
  return { ...f, task, run, id, instanceId, activationToken, args, launch,
    activation: () => result(f.socket, "acp_worker_initial", args, id),
    receipt: () => result(f.socket, "acp_worker_initial_status", keys, id) };
}

test("bound ACP worker rollback never launches the agent and immutable environment rejects conflicts", async () => {
  const f = workerFixture("ready");
  assert.match(String((await f.launch({ CORRAL_RUN: "wrong-run" })).error), /conflicting ACP worker binding/);
  const finished = f.launch();
  try {
    const hello = await ready(f.socket);
    assert.deepEqual([hello.initial_admitted, hello.cwd, hello.generation, hello.task, hello.run],
      [false, f.dir, f.instanceId, f.task, f.run]);
    assert.equal((hello.capabilities as {input: boolean}).input, false);
    assert.ok(can(await result(f.socket, "get_state"), "send")?.unavailable);
    assert.equal((await send(f.socket, "pre-initial", "owner cannot race initial")).disposition, "rejected");
    for (const id of [f.id, "initial:another-run"]) {
      assert.match(String((await send(f.socket, id, "forged initial")).reason), /reserved/);
    }
    assert.equal((await f.receipt()).reason, "initial_not_received");
    assert.equal(existsSync(f.pidFile), false);
    const before = readAcpJournal(f.dir);
    assert.equal(before.record.status, "starting");
    assert.equal(before.receipts.size, 0);
    const binding = before.record.binding!;
    assert.deepEqual(workerEnvironment(binding, { LANG: "C", CORRAL_FRESH: "1", CORRAL_OWNER_SOCKET: "/private" }),
      { LANG: "C", CORRAL_NEXT_ROOT: f.dir, CORRAL_TASK: f.task, CORRAL_RUN: f.run, CORRAL_ACTOR: "agent" });
    for (const key of ["CORRAL_NEXT_ROOT", "CORRAL_RUN", "CORRAL_TASK", "CORRAL_ACTOR"]) {
      assert.throws(() => workerEnvironment(binding, { [key]: "injected" }), /conflicting ACP worker binding/);
    }
    await result(f.socket, "shutdown");
    assert.deepEqual(await finished, { error: undefined });
    assert.equal(existsSync(f.pidFile), false);
    assert.equal(existsSync(f.socket), false);
    const { record } = readAcpJournal(f.dir);
    assert.equal(record.status, "stopped");
    assert.equal(record.writer_unexposed, true);
  } finally {
    await request(f.socket, "shutdown").catch(() => {});
    await finished;
    f.remove();
  }
});

test("bound ACP worker verifies the initial payload and reconciles a lost bridge reply without replay", { timeout: 10_000 }, async () => {
  const f = workerFixture("gated-worker");
  const finished = f.launch();
  try {
    await ready(f.socket);
    const submit = (args: Record<string, unknown>) => result(f.socket, "acp_worker_initial", args, f.id);
    for (const substitute of [{ activation_token: "b".repeat(64) }, { instance_id: "old-instance" }, { input_id: "initial:wrong-run" }]) {
      assert.equal((await request(f.socket, "acp_worker_initial", { ...f.args, ...substitute })).ok, false);
    }
    for (const text of ["x".repeat(ACP_INPUT_MAX_BYTES + 1), "\n".repeat(ACP_INPUT_MAX_BYTES / 2) + "x"]) {
      assert.equal((await submit({ ...f.args, text })).reason, "input_too_large");
    }
    assert.equal((await submit({ ...f.args, text: "different criteria" })).reason, "input_id_conflict");
    assert.equal(existsSync(f.pidFile), false);
    assert.equal(readAcpJournal(f.dir).receipts.size, 0);

    // Drop the launcher response while a deterministic barrier holds the initialize reply.
    const wire = createConnection(f.socket);
    try {
      await new Promise<void>((resolve, reject) => {
        wire.on("error", reject);
        wire.once("connect", () => wire.write(JSON.stringify({ version: BRIDGE_VERSION, id: f.id,
          command: "acp_worker_initial", args: f.args }) + "\n", error => error ? reject(error) : resolve()));
      });
      await until(async () => existsSync(f.methods) && readFileSync(f.methods, "utf8").includes("initialize") ? true : undefined);
    } finally { wire.destroy(); }
    assert.equal((await f.receipt()).reason, "initial_in_progress");
    assert.equal((await f.activation()).disposition, "pending");
    assert.equal((await send(f.socket, "still-early", "refuse while negotiating", "follow_up")).disposition, "rejected");
    assert.equal((await ready(f.socket)).initial_admitted, false);
    assert.equal(existsSync(f.prompts), false);
    writeFileSync(join(f.dir, "initialize"), "");
    const receipt = await until(async () => {
      const state = await f.receipt();
      return state.disposition === "started" ? state : undefined;
    });
    assert.deepEqual(receipt, { request_id: f.id, input: f.id, disposition: "started", turn: 1 });
    assert.deepEqual(await f.activation(), receipt);
    const active = await ready(f.socket);
    assert.equal(active.initial_admitted, true);
    assert.equal((active.capabilities as { text_attachment: boolean }).text_attachment, false);
    assert.equal((await result(f.socket, "submit_input", { origin: "owner", input_id: "worker-file", text: "upload",
      attachments: [{ id: "a1", kind: "file", name: "data.txt", bytes: 1, sha256: "0".repeat(64) }] })).disposition, "rejected");
    assert.equal(readAcpJournal(f.dir).record.initial_admitted, true);
    assert.doesNotMatch(readFileSync(join(f.dir, ACP_RECORD_NAME), "utf8"), new RegExp(f.activationToken));
    assert.deepEqual(JSON.parse(readFileSync(join(f.dir, "worker-env"), "utf8")), {
      CORRAL_NEXT_ROOT: f.dir, CORRAL_TASK: f.task, CORRAL_RUN: f.run, CORRAL_ACTOR: "agent",
    });
    assert.equal((await send(f.socket, "follow", "owner follow-up", "follow_up")).disposition, "queued");
    assert.equal((await result(f.socket, "cancel", { turn: 1 })).requested, true);
    writeFileSync(join(f.dir, "confirm"), "");
    const prompts = await until(async () => {
      const prompts = readFileSync(f.prompts, "utf8").trim().split("\n");
      return prompts.length === 2 ? prompts.map(line => JSON.parse(line)) : undefined;
    });
    assert.deepEqual(prompts, [workerInitialText, "owner follow-up"]);
    await result(f.socket, "shutdown");
    assert.deepEqual(await finished, { error: undefined });
    assertReaped(f.pidFile);
    assert.equal(readAcpJournal(f.dir).record.writer_unexposed, undefined);
    assert.equal(readAcpJournal(f.dir).receipts.get(f.id)?.status, "interrupted");
  } finally {
    await request(f.socket, "shutdown").catch(() => {});
    await finished;
    f.remove();
  }
});

test("bound ACP worker negotiation failure retains the initial receipt without forwarding or falling back", async () => {
  const f = workerFixture("wrong-version");
  const finished = f.launch();
  try {
    await ready(f.socket);
    assert.equal(existsSync(f.pidFile), false);
    const reply = await f.activation();
    assert.equal(reply.disposition, "rejected");
    assert.equal(reply.reason, "protocol_version");
    assert.match(String((await finished).error), /ACP subprocess or session lost/);
    assertReaped(f.pidFile);
    assert.equal(existsSync(f.prompts), false);
    const state = readAcpJournal(f.dir);
    assert.equal(state.record.status, "lost");
    assert.equal(state.record.initial_admitted, undefined);
    assert.equal(state.receipts.get(f.id)?.status, "interrupted");
  } finally {
    await request(f.socket, "shutdown").catch(() => {});
    await finished;
    f.remove();
  }
});

test("bound ACP worker retains an ambiguous first turn without replay on host restart", { timeout: 10_000 }, async () => {
  const f = workerFixture("exit-on-request");
  const finished = f.launch();
  try {
    await ready(f.socket);
    assert.equal((await f.activation()).disposition, "started");
    await until(async () => existsSync(f.prompts) ? true : undefined);
    assert.equal(readAcpJournal(f.dir).receipts.get(f.id)?.status, "delivery_unknown");
    writeFileSync(join(f.dir, "exit-agent"), "");
    assert.match(String((await finished).error), /ACP subprocess or session lost/);
    assert.equal(readAcpJournal(f.dir).receipts.get(f.id)?.status, "delivery_unknown");
    assert.match(String((await f.launch()).error), /could not create a fresh private ACP session journal/);
    assert.equal(readFileSync(f.prompts, "utf8").trim(), JSON.stringify(workerInitialText));
  } finally {
    await request(f.socket, "shutdown").catch(() => {});
    await finished;
    f.remove();
  }
});

test("bound ACP workers require attended cards and deny unattended requests even with an owner connected", { timeout: 10_000 }, async () => {
  for (const interaction of ["attended", "unattended"] as const) {
    const f = workerFixture("permission", interaction);
    const finished = f.launch();
    try {
      await ready(f.socket);
      const owner = createConnection(f.socket);
      try {
        await new Promise<void>((resolve, reject) => { owner.once("connect", resolve); owner.on("error", reject); });
        assert.equal((await f.activation()).disposition, "started");
        if (interaction === "attended") {
          const card = await until(async () => ((await result(f.socket, "cards")).cards as { id: string; kind: string }[])[0]);
          assert.equal(card.kind, "permission");
          assert.equal((await result(f.socket, "card_answer", { card: card.id, answers: [{ options: ["deny"] }], device: "owner-1" })).status,
            "answered");
        } else {
          assert.match(can(await result(f.socket, "get_state"), "cards")?.unavailable ?? "", /unattended/i);
          assert.deepEqual((await result(f.socket, "cards")).cards, []);
        }
        await until(async () => existsSync(join(f.dir, "decisions")) ? true : undefined);
        const entry = entries(f.dir).find(value => value.acpPermissionReceipt)?.acpPermissionReceipt;
        assert.equal(entry?.decision, "denied");
        assert.equal(entry?.reason, interaction === "attended" ? "owner" : "unattended");
      } finally { owner.destroy(); }
    } finally {
      await request(f.socket, "shutdown").catch(() => {});
      assert.deepEqual(await finished, { error: undefined });
      f.remove();
    }
  }
});

test("ACP workbench exposes bounded harness replacements, context observations and exact question cards", async () => {
  const f = fixture("workbench");
  const finished = start(f);
  try {
    const hello = await ready(f.socket);
    assert.equal((hello.capabilities as { questions: boolean }).questions, true);
    assert.deepEqual(await result(f.socket, "commands"), { commands: [] });
    assert.deepEqual(await result(f.socket, "plan"), { stale: false, history: [] });
    for (const command of ["changes", "change_file"]) {
      assert.equal(await request(f.socket, command).then(r => r.ok ? null : r.error.code), "acp_unavailable");
    }
    assert.equal((await send(f.socket, "observe", "inspect")).disposition, "started");
    const card = await until(async () => ((await result(f.socket, "cards")).cards as {id: string; kind: string}[])[0]);
    assert.equal(card.kind, "question");
    assert.match(card.id, new RegExp(`^acp-question:${hello.instance_id}:`));
    const live = await result(f.socket, "live_since", { seq: 0 });
    assert.deepEqual(pageEvents(live).filter(e => e.kind === "live_part").map(e => e.part), ["commands", "plan"]);
    const state = live.state as Record<string, unknown>;
    assert.deepEqual(state.acp_observation, { title: "Inspect code", context_used: 23, context_size: 512,
      cost_amount: 0.25, cost_currency: "USD" });
    assert.equal((state.usage as { reported: boolean }).reported, false);
    assert.deepEqual((state.cards as { id: string }[]).map(card => card.id), [card.id]);
    assert.deepEqual(await result(f.socket, "commands"), { commands: [
      { name: "verify", description: "Verify tests", source: "host", args_hint: "<target>" },
    ] });
    type Plan = { title: string; revision: number; steps: { id: string; text: string; state: string }[] };
    const page = await result(f.socket, "plan");
    const plan = page.plan as Plan;
    assert.equal(plan.title, "Harness plan");
    assert.equal(plan.steps[0]?.text, "Read code");
    assert.equal(plan.steps[0]?.state, "done");
    assert.equal(plan.steps[1]?.state, "in_progress");
    assert.ok(Buffer.byteLength(JSON.stringify(page)) <= SESSION_PART_MAX);
    assert.equal(typeof page.next, "string");
    const tail = (await result(f.socket, "plan", { after: page.next })).plan as Plan;
    assert.equal(tail.revision, plan.revision);
    assert.equal(new Set([...plan.steps, ...tail.steps].map(step => step.id)).size, 100);
    assert.deepEqual(await result(f.socket, "card_answer", { card: card.id, answers: [{ options: ["tests"] }] }), { status: "answered" });
    const decision = await until(async () => {
      const path = join(f.dir, "decisions");
      return existsSync(path) ? JSON.parse(readFileSync(path, "utf8")) : undefined;
    });
    assert.deepEqual(decision, { action: "accept", content: { check: "tests" } });
    assert.ok(!entries(f.dir).some(entry => entry.acpPermissionReceipt));
  } finally {
    await request(f.socket, "shutdown").catch(() => {});
    await finished;
    f.remove();
  }
});

test("ACP checkout changes reuses the captured root/base and does not read replaced Git metadata", async () => {
  const f = checkoutFixture();
  const launch = f.make("changes", "build");
  const running = runAcpHost(launch.path);
  void running.catch(() => {});
  try {
    const hello = await ready(launch.socket);
    assert.equal((hello.capabilities as { changes: boolean }).changes, true);
    writeFileSync(join(launch.expectedCwd, "new.txt"), "inside\n");
    writeFileSync(join(f.repo, "other.txt"), "outside\n");
    const page = await result(launch.socket, "changes", { comparison: "session" });
    assert.equal(page.root, launch.expectedCwd);
    assert.equal(page.base, f.base);
    assert.ok((page.comparisons as { id: string; label: string }[]).some(c => c.id === "session" && c.label === "Checkout changes"));
    const paths = (page.files as { path: string }[]).map(file => file.path);
    assert.ok(paths.includes("new.txt"));
    assert.ok(!paths.includes("other.txt"));
    const patch = await result(launch.socket, "change_file", { comparison: "session", scope: "bound", path: "new.txt" });
    assert.match(String(patch.patch), /\+inside/);
    const before = await result(launch.socket, "live_since", { seq: 0 });
    writeFileSync(join(launch.expectedCwd, "new.txt"), "inside\nreplacement\n");
    await result(launch.socket, "changes", { comparison: "session" });
    const after = await result(launch.socket, "live_since", { seq: before.last });
    assert.ok(pageEvents(after).some(e => e.kind === "live_part" && e.part === "changes"));
    const unknownScope = await request(launch.socket, "changes", { comparison: "session", scope: "arbitrary" });
    assert.ok(!unknownScope.ok && unknownScope.error.code === "bad_input");
    renameSync(join(launch.expectedCwd, ".git"), join(launch.expectedCwd, ".git-saved"));
    const detached = await request(launch.socket, "changes", { comparison: "session" });
    assert.ok(!detached.ok && detached.error.code === "acp_unavailable");
    assert.equal(((await ready(launch.socket)).capabilities as { changes: boolean }).changes, false);
  } finally {
    await request(launch.socket, "shutdown").catch(() => {});
    await running;
    f.remove();
  }
});

test("ACP validates text upload batches before journal admission and sends only provider-visible bodies", async () => {
  const f = fixture("files");
  const finished = start(f);
  try {
    await ready(f.socket);
    const attachmentDir = join(f.dir, "runtime", "attachments");
    mkdirSync(attachmentDir, { recursive: true, mode: 0o700 });
    const stash = (id: string, bytes: Buffer, kind = "file", name = "notes.txt", media_type = "text/plain") => {
      const sha256 = createHash("sha256").update(bytes).digest("hex");
      writeFileSync(join(attachmentDir, sha256), bytes, { mode: 0o600 });
      return { id, bytes: bytes.length, kind, name, media_type, sha256 };
    };
    const body = "private file contents 🌿";
    const a = stash("a1", Buffer.from(body));
    const png = stash("a2", Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==", "base64"), "image", "dot.png", "image/png");
    const b = stash("a3", Buffer.from("additional data"));
    const badUtf8 = stash("a4", Buffer.from([0xff]));
    const tampered = stash("a4", Buffer.from("aaaa"));
    writeFileSync(join(attachmentDir, tampered.sha256), "bbbb");
    const sendFiles = (input_id: string, attachments: unknown[], text = "Please compare", busy_policy = "prompt") =>
      result(f.socket, "submit_input", { origin: "owner", input_id, text, busy_policy, attachments });
    assert.equal((await sendFiles("nonunicode", [a, badUtf8])).disposition, "rejected");
    assert.equal((await sendFiles("tampered", [a, tampered])).disposition, "rejected");
    assert.equal((await sendFiles("over-limit", [{ ...a, bytes: 64 * 1024 }, b])).disposition, "rejected");
    assert.equal((await sendFiles("over-count", [a, png, b, tampered, { ...a, id: "a5" }])).disposition, "rejected");
    assert.equal(readAcpJournal(f.dir).receipts.size, 0);
    assert.equal((await sendFiles("files", [a, png, b])).disposition, "started");
    const wire = await until(async () => {
      const path = join(f.dir, "prompt-frames");
      return existsSync(path) ? JSON.parse(readFileSync(path, "utf8")) : undefined;
    }) as { type: string; text: string }[];
    assert.deepEqual(wire.map(block => block.type), ["text", "image"]);
    const entry = entries(f.dir).find(entry => entry.message?.corralRequestId === "files");
    const note = entry?.message?.content[0];
    assert.equal(note?.type, "text");
    assert.ok(!note.text.includes(body) && !note.text.includes("additional data"));
    assert.match(note.text, /a1 file "notes\.txt".+sha256:[a-f0-9]{64}/);
    assert.equal(wire[0]?.text, `${note.text}\n<attachment a1 sha256:${a.sha256}>\n${body}\n</attachment a1 sha256:${a.sha256}>` +
      `\n<attachment a3 sha256:${b.sha256}>\nadditional data\n</attachment a3 sha256:${b.sha256}>`);
    assert.equal((await sendFiles("files", [a, png, b])).turn, 1);
    assert.equal((await sendFiles("files", [a, png, { ...b, sha256: a.sha256 }])).reason, "input_id_conflict");
    assert.equal((await sendFiles("files", [{ ...a, kind: "image", media_type: "image/png" }, png, b])).reason, "input_id_conflict");
    assert.equal((await sendFiles("files", [], note.text)).reason, "input_id_conflict");
    assert.equal((await sendFiles("busy", [a], "again", "follow_up")).disposition, "rejected");
    assert.equal(readAcpJournal(f.dir).receipts.size, 1);
  } finally {
    await request(f.socket, "shutdown").catch(() => {});
    await finished;
    f.remove();
  }
});
