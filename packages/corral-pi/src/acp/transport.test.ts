import assert from "node:assert/strict";
import { tmpdir } from "node:os";
import { realpathSync } from "node:fs";
import { test } from "node:test";
import { setTimeout as delay } from "node:timers/promises";
import { AcpRequestError, AcpResponseError, AcpTransport } from "./transport.ts";
import type { AcpTransportCallbacks } from "./transport.ts";

const MIB = 1024 * 1024;
const secret = "raw-peer-secret-must-not-escape";
const fixture = `
  const readline = require('node:readline');
  const send = (fields) => process.stdout.write(JSON.stringify({jsonrpc:'2.0', ...fields})+'\\n');
  const reply = (id, result) => send({id, result});
  const onMessage = (fn) => readline.createInterface({input:process.stdin}).on('line', (line) => fn(JSON.parse(line)));
  const secret = ${JSON.stringify(secret)};
`;

function peer(code: string, callbacks?: AcpTransportCallbacks, args: string[] = [], env?: NodeJS.ProcessEnv) {
  return AcpTransport.start({ command: process.execPath, args: ["-e", fixture + code, "--", ...args], cwd: tmpdir(), env }, callbacks);
}

const timeout = { timeout: 6_000 };

test("spawn argv and cwd literally; pipeline requests, notifications and cancellation during a prompt", timeout, async () => {
  const events: unknown[] = [];
  const args = ["arg with spaces", '$(not-a-command); "quote"'];
  const env = { ...process.env, CORRAL_TASK: "task", CORRAL_RUN: "run", CORRAL_ACTOR: "agent", CORRAL_FRESH: "1", ACP_FIXTURE: "preserved" };
  let rpc: AcpTransport;
  rpc = peer(`
    let prompt, check;
    onMessage((m) => {
      if (m.method === 'prompt') {
        prompt = m.id;
        process.stderr.write(secret);
        const first = Buffer.from(JSON.stringify({jsonrpc:'2.0', method:'delta', params:'🌱'})+'\\n');
        const split = first.indexOf(Buffer.from('🌱')) + 1;
        process.stdout.write(first.subarray(0, split));
        setTimeout(() => {
          const tail = [
            {jsonrpc:'2.0', method:'delta', params:'next'},
            {jsonrpc:'2.0', method:'nested', id:'peer-id', params:{ok:true}},
          ].map(JSON.stringify).join('\\n');
          process.stdout.write(Buffer.concat([first.subarray(split), Buffer.from(tail+'\\n')]));
        }, 5);
      } else if (m.method === 'check') {
        check = m.id;
        send({method:'ready-to-cancel'});
      } else if (m.method === 'cancel') {
        reply(check, 'cancel seen');
      } else if (m.id === 'peer-id') {
        reply(prompt, {pid:process.pid, argv:process.argv.slice(-2), cwd:process.cwd(), result:m.result,
          authority:['CORRAL_TASK','CORRAL_RUN','CORRAL_ACTOR','CORRAL_FRESH'].map((k)=>process.env[k] ?? null),
          fixture:process.env.ACP_FIXTURE});
      }
    });
  `, {
    notification(method, params) {
      if (method === "ready-to-cancel") return rpc.notify("cancel");
      events.push(params);
    },
    async request(method, params) {
      assert.equal(method, "nested");
      assert.deepEqual(params, { ok: true });
      return rpc.request("check", {}, 2_000);
    },
  }, args, env);
  let pid = 0;
  try {
    const { pid: ownedPid, ...rest } = await rpc.request("prompt", {}, 2_000) as { pid: number };
    pid = ownedPid;
    assert.deepEqual(rest, { argv: args, cwd: realpathSync(tmpdir()), result: "cancel seen", authority: [null, null, null, null], fixture: "preserved" });
    assert.deepEqual(events, ["🌱", "next"]);
    assert.equal(rpc.stderrActivity, "present");
    assert.equal(env.CORRAL_TASK, "task");
  } finally {
    const close = rpc.close();
    assert.equal(rpc.close(), close);
    await close;
  }
  assert.ok(pid > 1);
  assert.throws(() => process.kill(pid, 0), { code: "ESRCH" });
  assert.throws(() => process.kill(-pid, 0), { code: "ESRCH" });
});

test("never surfaces agent error contents or sends callback errors verbatim", timeout, async () => {
  const rpc = peer(`
    let id;
    onMessage((m) => {
      if (m.method === 'reject') {
        process.stderr.write(secret.repeat(5000));
        send({id:m.id, error:{code:-999, message:secret, data:{secret}}});
      } else if (m.method === 'client-errors') {
        id = m.id;
        send({id:'first', method:'bad-params'});
        send({id:'second', method:'throws'});
      } else if (m.id === 'first' || m.id === 'second') {
        send({method:'captured', params:m.error});
        if (m.id === 'second') reply(id, true);
      }
    });
  `, {
    request(method) {
      if (method === "bad-params") throw new AcpResponseError(-32602);
      throw new Error(secret);
    },
    notification(method, params) { if (method === "captured") captured.push(params); },
  });
  const captured: unknown[] = [];
  try {
    await assert.rejects(rpc.request("reject", {}, 2_000), (error: unknown) =>
      error instanceof AcpRequestError && error.message === "ACP agent rejected the request");
    assert.equal(await rpc.request("client-errors", {}, 2_000), true);
    assert.deepEqual(captured, [
      { code: -32602, message: "Invalid params" },
      { code: -32603, message: "Internal error" },
    ]);
    for (let i = 0; i < 100 && rpc.stderrActivity !== "saturated"; i++) await delay(5);
    assert.equal(rpc.stderrActivity, "saturated");
  } finally { await rpc.close(); }
});

test("enforces byte limits in both directions, including exact limit and split newline", timeout, async () => {
  const rpc = peer(`
    onMessage((m) => {
      const response = {jsonrpc:'2.0',id:m.id,result:''};
      response.result = 'x'.repeat(${MIB}-Buffer.byteLength(JSON.stringify(response)));
      process.stdout.write(JSON.stringify(response));
      setTimeout(() => process.stdout.write('\\n'), 5);
    });
  `);
  try {
    await assert.rejects(rpc.notify("oversize", "é".repeat(6 * MIB)), /outbound frame limit/);
    const id = 1;
    const base = Buffer.byteLength(JSON.stringify({ jsonrpc: "2.0", id, method: "fit", params: "" }));
    const responseBase = Buffer.byteLength(JSON.stringify({ jsonrpc: "2.0", id, result: "" }));
    const result = await rpc.request("fit", "x".repeat(MIB - base), 2_000);
    assert.equal(typeof result === "string" && result.length, MIB - responseBase);
  } finally { await rpc.close(); }
});

for (const [name, output, error] of [
  ["oversize unterminated frame", `process.stdout.write('x'.repeat(${MIB + 1}));`, /inbound frame limit/],
  ["invalid UTF-8", "process.stdout.write(Buffer.from([0xc3, 10]));", /Invalid ACP JSON frame/],
  ["malformed JSON", "process.stdout.write(secret+'\\n');", /Invalid ACP JSON frame/],
  ["ambiguous envelope", "send({id:m.id, result:0, error:{code:-1,message:secret}});", /Invalid ACP JSON-RPC message/],
] as const) {
  test(`fails closed on ${name}`, timeout, async () => {
    let closed = 0;
    const rpc = peer(`onMessage((m)=>{${output}});`, { onClose() { closed++; } });
    await assert.rejects(rpc.request("start", {}, 2_000), error);
    await rpc.close();
    assert.equal(closed, 1);
  });
}

test("bounds outstanding requests without consuming the notification path", timeout, async () => {
  const ack = Promise.withResolvers<void>();
  const rpc = peer(`onMessage((m)=>{if(m.method==='cancel') send({method:'ack'});});`, {
    notification(method) { if (method === "ack") ack.resolve(); },
  });
  const pending = Promise.allSettled(Array.from({ length: 32 }, () => rpc.request("hold")));
  try {
    await assert.rejects(rpc.request("overflow"), /in-flight request limit/);
    await rpc.notify("cancel");
    await ack.promise;
  } finally { await rpc.close(); }
  assert.equal((await pending).filter(result => result.status === "rejected").length, 32);
});

test("bounds the send queue when peer stops consuming input", timeout, async () => {
  const rpc = peer("setInterval(()=>{},1000);");
  try {
    const frame = "x".repeat(MIB - 100);
    // The queue holds one maximal (image) prompt plus four inbound-sized frames: 16 MiB.
    const writes = await Promise.allSettled(Array.from({ length: 17 }, () => rpc.notify("blocked", frame)));
    const fifth = writes[16];
    assert.equal(fifth?.status, "rejected");
    assert.match(fifth?.status === "rejected" ? fifth.reason.message : "", /outbound queue limit/);
  } finally { await rpc.close(); }
});

test("bounds concurrent inbound callbacks and fails closed on overload", timeout, async () => {
  const blocked = Promise.withResolvers<void>();
  const rpc = peer(`onMessage(()=>{for(let i=0; i<65; i++) send({id:'peer'+i, method:'blocked'});});`, {
    request() { return blocked.promise; },
  });
  try { await assert.rejects(rpc.request("start", {}, 2_000), /inbound callback limit/); }
  finally { blocked.resolve(); await rpc.close(); }
});

test("timed-out response cannot complete another request", timeout, async () => {
  const rpc = peer(`
    let old;
    onMessage((m)=>{
      if(m.method==='late') old=m.id;
      else { if(old!==undefined) reply(old, 'old'); reply(m.id, 'new'); }
    });
  `);
  try {
    assert.equal(await rpc.request("ready", {}, 2_000), "new");
    await assert.rejects(rpc.request("late", {}, 50), /request deadline/);
    assert.equal(await rpc.request("next", {}, 2_000), "new");
  } finally { await rpc.close(); }
});

test("close during startup coalesces; spawn failure does not include paths", timeout, async () => {
  const immediate = peer("setInterval(()=>{},1000);");
  const cleanup = immediate.close();
  assert.equal(immediate.close(), cleanup);
  await cleanup;
  const failed = AcpTransport.start({ command: `/nonexistent/${secret}`, cwd: tmpdir(), args: [] });
  await assert.rejects(failed.request("init", {}, 2_000), (error: unknown) =>
    error instanceof Error && error.message.includes("ACP agent") && !error.message.includes(secret));
  await failed.close();
});

test("reports uncertainty when group absence cannot be proven, without post-reap destructive signals", timeout, async (t) => {
  const rpc = peer(`onMessage((m)=>reply(m.id,process.pid));`);
  try {
    const pid = await rpc.request("identity", {}, 2_000) as number;
    const realKill = process.kill;
    let observedProbe = false;
    const lateSignals: unknown[] = [];
    t.mock.method(process, "kill", (target: number, signal: string | number) => {
      if (target === -pid && signal === 0) { observedProbe = true; return true; }
      if (target === -pid && observedProbe) { lateSignals.push(signal); return true; }
      return realKill(target, signal);
    });
    await assert.rejects(rpc.close(), /owned process group shutdown could not be verified/);
    assert.equal(observedProbe, true);
    assert.deepEqual(lateSignals, []);
    assert.throws(() => realKill(pid, 0), { code: "ESRCH" });
  } finally { await rpc.close().catch(() => {}); }
});
