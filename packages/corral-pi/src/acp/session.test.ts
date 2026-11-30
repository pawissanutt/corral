import assert from "node:assert/strict";
import { setImmediate as nextTick } from "node:timers/promises";
import { test } from "node:test";
import { AcpSession, TURN_TEXT_MAX, type AcpPermissionRequest, type AcpQuestionOutcome, type AcpQuestionRequest, type AcpSessionHooks, type AcpSessionUpdate } from "./session.ts";
import type { AcpTransportCallbacks } from "./transport.ts";

const sessionId = "agent-session";
const launch = { command: "fake-agent", args: ["acp"], cwd: "/fake/cwd" };
type Request = { method: string; params: unknown; deadlineMs?: number };

class Agent {
  callbacks?: AcpTransportCallbacks;
  requests: Request[] = [];
  notifications: Omit<Request, "deadlineMs">[] = [];
  closes = 0;
  script: Record<string, (request: Request) => unknown> = {};
  opened: Record<string, unknown> = { sessionId };
  promptReply = Promise.withResolvers<unknown>();

  session(hooks?: AcpSessionHooks, expected: Parameters<AcpSession["start"]>[0] = launch) {
    return new AcpSession(hooks, (options, callbacks) => {
      assert.deepEqual(options, expected);
      this.callbacks = callbacks;
      return this;
    });
  }

  async request(method: string, params?: unknown, deadlineMs?: number) {
    const request = { method, params, deadlineMs };
    this.requests.push(request);
    if (this.script[method]) return this.script[method](request);
    if (method === "initialize") return { protocolVersion: 1 };
    if (method === "session/new") return this.opened;
    if (method === "session/prompt") return this.promptReply.promise;
    throw new Error("unexpected RPC; sensitive detail");
  }

  async notify(method: string, params?: unknown) { this.notifications.push({ method, params }); }
  async close() { this.closes++; this.callbacks?.onClose?.(); }
  loss() { this.callbacks?.onClose?.(); }
  update(update: unknown, id: unknown = sessionId) {
    return this.callbacks?.notification?.("session/update", { sessionId: id, update });
  }
  question(overrides: Record<string, unknown> = {}, id = 456) {
    return this.callbacks?.request?.("elicitation/create", {
      mode: "form", sessionId, message: "How much detail?",
      requestedSchema: questionSchema({ type: "string", enum: ["brief", "full"] }), ...overrides,
    }, id);
  }
  permission(options: unknown, id: unknown = sessionId) {
    return this.callbacks?.request?.("session/request_permission", {
      sessionId: id, options,
      toolCall: { toolCallId: "call-1", title: "sensitive title", rawInput: { key: "secret" } },
    }, 123);
  }
}

const commands = (...names: string[]) => ({
  sessionUpdate: "available_commands_update", availableCommands: names.map(name => ({ name, description: "" })),
});
const questionSchema = (field: Record<string, unknown>) => ({ type: "object", required: ["detail"], properties: { detail: field } });
const decline = { action: "decline" } as const;
const cancelQuestion = { action: "cancel" } as const;
const select = (id: string, category: string, currentValue: string, ...values: string[]) => ({
  id, category, type: "select", currentValue, options: [{ group: "native", options: values.map(value => ({ value })) }],
});
const modes = { currentModeId: "ask", availableModes: [{ id: "ask" }, { id: "build" }] };
const models = { currentModelId: "m1", availableModels: [{ modelId: "m1" }, { modelId: "m2" }] };
const rejectOnce = { optionId: "deny", kind: "reject_once", name: "private rejection title" };
const allowAlways = { optionId: "allow", kind: "allow_always", name: "private grant title" };
const cancelled = { outcome: { outcome: "cancelled" } };
const rejected = { outcome: { outcome: "selected", optionId: "deny" } };

test("ACP v1 opens one session, with no client services and no implicit setters", async () => {
  const agent = new Agent();
  agent.opened = { sessionId, modes, models, configOptions: [select("eff", "thought_level", "low", "low", "high")] };
  agent.script.initialize = () => ({ protocolVersion: 1, agentCapabilities: { loadSession: true, private: "not recorded" } });
  const session = agent.session();
  assert.equal(Boolean(session.negotiated), false);
  await session.start(launch);
  assert.equal(session.state, "idle");
  assert.equal(session.loadSessionAvailable, true);
  assert.equal(session.negotiated?.agent_session_id, sessionId);
  assert.equal(session.negotiated?.question_form, false);
  assert.deepEqual(session.negotiated?.options, { mode: "ask", model: "m1", effort: "low" });
  assert.deepEqual(session.negotiated?.settings.requested, {});
  assert.deepEqual(session.negotiated?.settings.options.map(option => [option.id, option.current_value]),
    [["eff", "low"], ["legacy:mode", "ask"], ["legacy:model", "m1"]]);
  assert.deepEqual(agent.requests.map(({ method, params }) => ({ method, params })), [
    { method: "initialize", params: { protocolVersion: 1, clientCapabilities: { fs: { readTextFile: false, writeTextFile: false }, terminal: false } } },
    { method: "session/new", params: { cwd: launch.cwd, mcpServers: [] } },
  ]);
  assert.equal(await session.cancel(), false);
  await assert.rejects(session.start(launch), /already started/);
  await session.stop();
  await session.stop();
  assert.equal(agent.closes, 1);
});

test("explicit advertised native values use exact selectors under one decreasing deadline", async () => {
  const agent = new Agent();
  const catalog = [select("primary-model", "model", "m1", "m1", "m2"), select("eff", "thought_level", "low", "low", "high")];
  agent.opened = { sessionId, modes, models, configOptions: catalog };
  agent.script.initialize = async () => {
    await new Promise(resolve => setTimeout(resolve, 15));
    return { protocolVersion: 1 };
  };
  agent.script["session/set_config_option"] = ({ params }) => {
    const { configId, value } = params as { configId: string; value: string };
    const option = catalog.find(entry => entry.id === configId);
    assert.ok(option);
    option.currentValue = value;
    return { configOptions: structuredClone(catalog) };
  };
  const session = agent.session();
  await session.start({ ...launch, mode: "ask", model: "m2", effort: "high" });
  assert.equal(session.state, "idle");
  assert.equal(session.loadSessionAvailable, false);
  assert.deepEqual(session.negotiated?.options, { mode: "ask", model: "m2", effort: "high" });
  assert.deepEqual(agent.requests.slice(2).map(({ method, params }) => ({ method, params })), [
    { method: "session/set_config_option", params: { sessionId, configId: "primary-model", value: "m2" } },
    { method: "session/set_config_option", params: { sessionId, configId: "eff", value: "high" } },
  ]);
  const deadlines = agent.requests.map(request => request.deadlineMs ?? Infinity);
  assert.ok((deadlines[0] ?? Infinity) <= 30_000);
  assert.ok((deadlines[1] ?? Infinity) < (deadlines[0] ?? 0));
  assert.ok(deadlines.every((deadline, index) => deadline > 0 && deadline <= (deadlines[index - 1] ?? 30_000)));
  await session.stop();
});

test("unadvertised, ambiguous, or unverified options fail closed", async () => {
  for (const cases of ["unsupported", "ambiguous", "wrong-current", "contradictory-update", "later-regression"] as const) {
    const agent = new Agent();
    const initial = select("native", "model", "m1", "m1", "m2");
    const configured = select("native", "model", "m2", "m1", "m2");
    const effort = select("eff", "thought_level", "low", "low", "high");
    agent.opened = { sessionId, modes, models, configOptions: [initial, effort] };
    if (cases === "ambiguous") agent.opened.configOptions = [initial, select("alternative", "model", "m1", "m1", "m2")];
    agent.script["session/set_config_option"] = ({ params }) => {
      // A notification that only restated the earlier state would be stale, not contradictory.
      if (cases === "contradictory-update") {
        agent.update({ sessionUpdate: "config_option_update", configOptions: [initial, select("eff", "thought_level", "high", "low", "high")] });
      }
      const settingEffort = (params as { configId: string }).configId === "eff";
      return { configOptions: [
        cases === "wrong-current" || settingEffort ? initial : configured,
        settingEffort ? select("eff", "thought_level", "high", "low", "high") : effort,
      ] };
    };
    const session = agent.session();
    await assert.rejects(session.start({ ...launch, model: "m2", effort: cases === "unsupported" ? "secret-invalid" : "high" }),
      { message: /^ACP requested option not (advertised|verified)$/ });
    assert.equal(session.state, "lost");
    assert.equal(agent.requests.filter(request => request.method === "session/set_config_option").length,
      cases === "unsupported" || cases === "ambiguous" ? 0 : cases === "wrong-current" || cases === "contradictory-update" ? 1 : 2);
    await session.stop();
    assert.equal(agent.closes, 1);
  }
});

test("a model change may drop the effort selector; only a request for that effort fails, and names it", async () => {
  for (const effort of [undefined, "high"]) {
    const agent = new Agent();
    const opened = [select("model", "model", "m1", "m1", "m2"), select("eff", "thought_level", "low", "low", "high")];
    agent.opened = { sessionId, configOptions: opened };
    agent.script["session/set_config_option"] = () => {
      // agy's late echo of the state before this change arrives ahead of the response.
      agent.update({ sessionUpdate: "config_option_update", configOptions: opened });
      return { configOptions: [select("model", "model", "m2", "m1", "m2")] };
    };
    const session = agent.session();
    const started = session.start({ ...launch, model: "m2", ...(effort ? { effort } : {}) });
    if (effort) {
      await assert.rejects(started, { reason: "effort_withdrawn" });
    } else {
      await started;
      assert.deepEqual(session.negotiated?.options, { model: "m2" });
    }
    await session.stop();
  }
});

test("legacy setters require matching identity and verification, not RPC ack alone", async () => {
  const agent = new Agent();
  agent.opened = { sessionId, modes, models };
  agent.script["session/set_mode"] = () => {
    agent.update({ sessionUpdate: "current_mode_update", currentModeId: "build" }, "wrong-session");
    return {};
  };
  agent.script["session/set_model"] = () => {
    agent.update({ sessionUpdate: "current_model_update", currentModelId: "m2" });
    return {};
  };
  const session = agent.session();
  const started = session.start({ ...launch, mode: "build", model: "m2" });
  await nextTick();
  assert.equal(session.state, "starting");
  assert.deepEqual(agent.requests.slice(2).map(request => request.method), ["session/set_mode"]);
  agent.update({ sessionUpdate: "current_mode_update", currentModeId: "build" });
  await started;
  assert.deepEqual(agent.requests.slice(2).map(({ method, params }) => ({ method, params })), [
    { method: "session/set_mode", params: { sessionId, modeId: "build" } },
    { method: "session/set_model", params: { sessionId, modelId: "m2" } },
  ]);
  await session.stop();
});

test("a legacy verification also expires at the original 30-second startup deadline", async ({ mock }) => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const agent = new Agent();
    agent.opened = { sessionId, modes };
    agent.script.initialize = () => new Promise(resolve => setTimeout(() => resolve({ protocolVersion: 1 }), 28_000));
    agent.script["session/set_mode"] = () => ({});
    const session = agent.session();
    const result = assert.rejects(session.start({ ...launch, mode: "build" }), { message: "ACP startup deadline exceeded" });
    mock.timers.tick(28_000);
    await nextTick();
    assert.equal(agent.requests.at(-1)?.method, "session/set_mode");
    mock.timers.tick(1_999);
    assert.equal(session.state, "starting");
    mock.timers.tick(1);
    await result;
    assert.equal(session.state, "lost");
    await session.stop();
    assert.equal(agent.closes, 1);
  } finally {
    mock.timers.reset();
  }
});

test("startup rejects wrong protocol or missing session ID without leaking payload", async () => {
  const versionAgent = new Agent();
  versionAgent.script.initialize = () => ({ protocolVersion: "1", private: "secret" });
  const version = versionAgent.session();
  await assert.rejects(version.start(launch), { message: "ACP protocol v1 required" });
  assert.equal(versionAgent.requests.length, 1);
  await version.stop();

  const identityAgent = new Agent();
  identityAgent.opened = { sessionId: 7, private: "secret" };
  const identity = identityAgent.session();
  await assert.rejects(identity.start(launch), { message: "ACP invalid session identity" });
  await identity.stop();
});

test("prompt projects only matched-session text and allowlisted tool summaries; default requests are denied", async () => {
  const agent = new Agent();
  const updates: AcpSessionUpdate[] = [];
  let limited = 0;
  const session = agent.session({ onUpdate: event => updates.push(event), onTextLimit: () => { limited++; } });
  await session.start(launch);
  assert.deepEqual(await agent.permission([allowAlways, rejectOnce]), cancelled);
  agent.update({ sessionUpdate: "agent_message_chunk", content: { type: "text", text: "not in a turn" } });
  const turn = session.prompt("user text");
  assert.deepEqual(agent.requests.at(-1), { method: "session/prompt", deadlineMs: Infinity, params: {
    sessionId, prompt: [{ type: "text", text: "user text" }],
  } });
  await assert.rejects(session.prompt("must not be sent"), /not idle/);
  const text = (value: string) => ({ sessionUpdate: "agent_message_chunk", content: { type: "text", text: value } });
  agent.update(text("foreign text"), "other-session");
  agent.update(text("\x1b[31mHello\x1b[0m\x07\u202e\nworld"));
  agent.update({ sessionUpdate: "agent_thought_chunk", content: { type: "text", text: "private reasoning" } });
  agent.update({ sessionUpdate: "agent_message_chunk", content: { type: "resource", uri: "secret" } });
  agent.update({ sessionUpdate: "tool_call", toolCallId: "one", kind: "execute", status: "pending", rawInput: "secret", title: "secret" });
  agent.update({ sessionUpdate: "tool_call_update", toolCallId: "one", kind: "wrong", status: "completed", rawOutput: "secret" });
  agent.update({ sessionUpdate: "tool_call_update", toolCallId: "bad\x1b[31m" });
  // A lone surrogate would make the journal line unreadable to a strict JSON reader.
  agent.update({ sessionUpdate: "tool_call_update", toolCallId: "two", rawInput: { "k\uD800": ["v\uDC00"] } });
  assert.deepEqual(updates.pop(), { kind: "tool", toolCallId: "two", rawInput: { "k\uFFFD": ["v\uFFFD"] } });
  // Deep nesting, though small, would exceed a strict reader's recursion limit.
  agent.update({ sessionUpdate: "tool_call_update", toolCallId: "two", rawOutput: JSON.parse("[".repeat(200) + "]".repeat(200)) });
  assert.deepEqual(updates.pop(), { kind: "tool", toolCallId: "two", rawOutput: { omitted: "too_deep" } });
  assert.deepEqual(updates, [
    { kind: "text", text: "Hello\nworld" },
    { kind: "thinking", text: "private reasoning" },
    { kind: "tool", toolCallId: "one", toolKind: "execute", status: "pending", title: "secret", rawInput: "secret" },
    { kind: "tool", toolCallId: "one", status: "completed", rawOutput: "secret" },
  ]);
  agent.update(text("X".repeat(300_000)));
  agent.update(text("over budget"));
  assert.equal(updates.length, 5);
  assert.equal(limited, 1);
  assert.equal(updates.at(-1)?.kind === "text" && (updates.at(-1) as { text: string }).text.length,
    TURN_TEXT_MAX - "Hello\nworld".length);
  for (const method of ["fs/read_text_file", "fs/write_text_file", "terminal/create", "_unknown"]) {
    await assert.rejects(async () => agent.callbacks?.request?.(method, { sessionId }, 42), { code: -32601 });
  }
  assert.deepEqual(await agent.permission([allowAlways, rejectOnce], "other-session"), cancelled);
  assert.deepEqual(await agent.permission([allowAlways, { ...allowAlways, optionId: "deny" }, rejectOnce]), cancelled);
  assert.deepEqual(await agent.permission([allowAlways]), cancelled);
  assert.deepEqual(await agent.permission([allowAlways, rejectOnce]), rejected);
  agent.promptReply.resolve({ stopReason: "end_turn", taskOutcome: "must not be forwarded", private: "secret" });
  assert.deepEqual(await turn, { kind: "completed", stopReason: "end_turn" });
  assert.equal(session.state, "idle");
  await session.stop();
});

test("prompt sends image blocks only to an agent that advertises image prompts", async () => {
  const image = { data: "AAAA", mimeType: "image/png" };
  const able = new Agent();
  able.script.initialize = () => ({ protocolVersion: 1, agentCapabilities: { promptCapabilities: { image: true } } });
  const session = able.session();
  await session.start(launch);
  assert.equal(session.negotiated?.prompt_image, true);
  const turn = session.prompt("t", undefined, [image]);
  assert.deepEqual(able.requests.at(-1)?.params, {
    sessionId, prompt: [{ type: "text", text: "t" }, { type: "image", mimeType: "image/png", data: "AAAA" }],
  });
  able.promptReply.resolve({ stopReason: "end_turn" });
  await turn;
  await session.stop();

  const plain = new Agent();
  const textOnly = plain.session();
  await textOnly.start(launch);
  await assert.rejects(textOnly.prompt("t", undefined, [image]), /image prompts/);
  assert.equal(plain.requests.some(request => request.method === "session/prompt"), false);
  assert.equal(textOnly.state, "idle");
  await textOnly.stop();
});

test("role hold receives exact projected request; cancelling releases it and awaits protocol confirmation", async () => {
  const agent = new Agent();
  const seen: AcpPermissionRequest[] = [];
  const updates: AcpSessionUpdate[] = [];
  const session = agent.session({ onUpdate: event => updates.push(event), holdPermission: (request, signal) => {
    seen.push(request);
    assert.equal(signal.aborted, false);
    return new Promise(() => {});
  } });
  await session.start(launch);
  const turn = session.prompt("go");
  const wrong = agent.permission([allowAlways, rejectOnce], "other-session");
  const permission = agent.permission([allowAlways, rejectOnce]);
  assert.deepEqual(await wrong, cancelled);
  assert.deepEqual(seen, [{ requestId: 123, sessionId, toolCallId: "call-1", grantSafe: false,
    toolCall: { toolCallId: "call-1", title: "sensitive title", rawInput: { key: "secret" } },
    options: [{ optionId: "allow", kind: "allow_always" }, { optionId: "deny", kind: "reject_once" }] }]);
  assert.equal(await session.cancel(), true);
  assert.deepEqual(await permission, cancelled);
  assert.equal(session.state, "cancelling");
  agent.update({ sessionUpdate: "agent_message_chunk", content: { type: "text", text: "finishing output" } });
  assert.deepEqual(updates, [{ kind: "text", text: "finishing output" }]);
  assert.deepEqual(agent.notifications, [{ method: "session/cancel", params: { sessionId } }]);
  assert.equal(await session.cancel(), false);
  await assert.rejects(session.prompt("must wait for confirmation"), /not idle/);
  agent.promptReply.resolve({ stopReason: "cancelled" });
  assert.deepEqual(await turn, { kind: "interrupted", reason: "cancelled" });
  assert.equal(session.state, "idle");
  await session.stop();
});

test("unconfirmed cancellation, invalid identity and transport loss never become idle", async () => {
  for (const mode of ["noncancelled", "foreign", "loss", "rpc-error"] as const) {
    const agent = new Agent();
    let losses = 0;
    const session = agent.session({ onLoss: () => { losses++; } });
    await session.start(launch);
    const turn = session.prompt("go");
    if (mode === "noncancelled") {
      assert.equal(await session.cancel(), true);
      agent.promptReply.resolve({ stopReason: "end_turn" });
      assert.deepEqual(await turn, { kind: "interrupted", reason: "cancel_unconfirmed" });
    } else if (mode === "foreign") {
      agent.promptReply.resolve({ sessionId: "foreign", stopReason: "end_turn" });
      assert.deepEqual(await turn, { kind: "lost", reason: "invalid_response" });
    } else if (mode === "loss") {
      assert.equal(await session.cancel(), true);
      agent.loss();
      assert.deepEqual(await turn, { kind: "lost", reason: "transport_lost" });
    } else {
      agent.promptReply.reject(new Error("raw failure detail"));
      assert.deepEqual(await turn, { kind: "lost", reason: "prompt_failed" });
    }
    assert.equal(session.state, "lost");
    await assert.rejects(session.prompt("must not be sent"), /not idle/);
    await session.stop();
    assert.equal(agent.closes, 1);
    assert.equal(losses, 1);
  }
});

test("an agent that never confirms cancellation is lost, with no second prompt", async ({ mock }) => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const agent = new Agent();
    const session = agent.session();
    await session.start(launch);
    const turn = session.prompt("go");
    assert.equal(await session.cancel(), true);
    mock.timers.tick(4_999);
    assert.equal(session.state, "cancelling");
    mock.timers.tick(1);
    assert.deepEqual(await turn, { kind: "interrupted", reason: "cancel_unconfirmed" });
    assert.equal(session.state, "lost");
    agent.promptReply.resolve({ stopReason: "cancelled" });
    await nextTick();
    assert.equal(session.state, "lost");
    await assert.rejects(session.prompt("never resend"), /not idle/);
    assert.equal(agent.requests.filter(request => request.method === "session/prompt").length, 1);
    await session.stop();
  } finally { mock.timers.reset(); }
});

test("explicit stop interrupts startup and a prompt without reporting transport loss", async () => {
  const untouched = new Agent();
  const neverStarted = untouched.session();
  await neverStarted.stop();
  await assert.rejects(neverStarted.start(launch), /already started/);
  assert.equal(untouched.closes, 0);

  const agent = new Agent();
  agent.script.initialize = () => new Promise(() => {});
  let losses = 0;
  const session = agent.session({ onLoss: () => { losses++; } });
  const starting = session.start(launch);
  const rejectedStart = assert.rejects(starting, { message: "ACP session stopped" });
  await session.stop();
  await rejectedStart;
  assert.deepEqual(agent.requests.map(request => request.method), ["initialize"]);
  assert.equal(agent.closes, 1);
  assert.equal(losses, 0);

  const activeAgent = new Agent();
  const active = activeAgent.session();
  await active.start(launch);
  const turn = active.prompt("go");
  await active.stop();
  assert.deepEqual(await turn, { kind: "interrupted", reason: "session_stopped" });
  assert.equal(active.state, "stopped");
  assert.equal(activeAgent.closes, 1);
});

test("an idle owner edit locks out prompts and concurrent edits until verified and audited", async () => {
  const agent = new Agent();
  agent.opened.configOptions = [select("native-mode", "mode", "ask", "ask", "build")];
  const pending = Promise.withResolvers<unknown>();
  agent.script["session/set_config_option"] = () => pending.promise;
  let audited = 0;
  const session = agent.session({ onOptionChanged(receipt, snapshot) {
    assert.equal(session.state, "configuring");
    assert.deepEqual(receipt, { actor: "owner:device", old_value: "ask", new_value: "build", config_id: "native-mode" });
    assert.deepEqual(snapshot.settings.requested, { mode: "ask" });
    assert.equal(snapshot.options.mode, "build");
    audited++;
  } });
  await session.start({ ...launch, mode: "ask" });
  await assert.rejects(session.setOption("native-mode", "build", "older", "owner:device"), { reason: "option_stale" });
  await assert.rejects(session.setOption("native-mode", "invented", "ask", "owner:device"), { reason: "option_not_advertised" });
  assert.equal(agent.requests.length, 2);
  const changed = session.setOption("native-mode", "build", "ask", "owner:device");
  assert.equal(session.state, "configuring");
  await assert.rejects(session.prompt("not sent"), { reason: "option_busy" });
  await assert.rejects(session.setOption("native-mode", "build", "ask", "owner:device"), { reason: "option_busy" });
  pending.resolve({ configOptions: [select("native-mode", "mode", "build", "ask", "build")] });
  await changed;
  assert.equal(session.state, "idle");
  assert.equal(audited, 1);
  assert.equal(session.negotiated?.settings.options[0]?.current_value, "build");
  const turn = session.prompt("after audit");
  await assert.rejects(session.setOption("native-mode", "ask", "build", "owner:device"), { reason: "option_busy" });
  agent.promptReply.resolve({ stopReason: "end_turn" });
  await turn;
  await session.stop();
});

test("uncertain native settings or an unavailable audit close the session without a receipt", async () => {
  for (const failure of ["dropped", "different", "loss", "audit"] as const) {
    const agent = new Agent();
    const initial = select("mode", "mode", "ask", "ask", "build");
    const model = select("model", "model", "a", "a", "b");
    agent.opened.configOptions = [initial, model];
    let attempts = 0;
    const session = agent.session({ onOptionChanged() {
      attempts++;
      throw new Error("private filesystem detail");
    } });
    agent.script["session/set_config_option"] = () => {
      if (failure === "loss") { agent.loss(); return new Promise(() => {}); }
      const ack = failure === "different" ? initial : { ...initial, currentValue: "build" };
      // An agent may drop other selectors, never the one it was asked to change.
      return { configOptions: failure === "dropped" ? [model] : [ack, model] };
    };
    await session.start(launch);
    await assert.rejects(session.setOption("mode", "build", "ask", "actor"), {
      reason: failure === "audit" ? "option_audit_failed" : failure === "loss" ? "transport_lost" : "option_unverified",
    });
    assert.equal(attempts, failure === "audit" ? 1 : 0);
    assert.equal(session.state, "lost");
    await assert.rejects(session.prompt("must not be sent"), { reason: "option_busy" });
    await session.stop();
    assert.equal(agent.closes, 1);
  }
});

test("an owner model change may drop the effort selector", async () => {
  const agent = new Agent();
  const effort = select("eff", "thought_level", "low", "low", "high");
  agent.opened.configOptions = [select("model", "model", "a", "a", "b"), effort];
  let receipts = 0;
  const session = agent.session({ onOptionChanged: () => { receipts++; } });
  agent.script["session/set_config_option"] = () => ({ configOptions: [select("model", "model", "b", "a", "b")] });
  await session.start(launch);
  await session.setOption("model", "b", "a", "actor");
  assert.equal(receipts, 1);
  assert.equal(session.state, "idle");
  assert.deepEqual(session.negotiated?.options, { model: "b" });
  await session.stop();
});

test("legacy owner edit needs same-session current update; missing verification times out", async ({ mock }) => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    for (const acknowledged of [true, false]) {
      const agent = new Agent();
      agent.opened.modes = modes;
      agent.script["session/set_mode"] = () => ({});
      let receipts = 0;
      const session = agent.session({ onOptionChanged: () => { receipts++; } });
      await session.start(launch);
      const change = session.setOption("legacy:mode", "build", "ask", "actor");
      const result = acknowledged ? change : assert.rejects(change, { reason: "option_timeout" });
      agent.update({ sessionUpdate: "current_mode_update", currentModeId: "build" }, "wrong-session");
      await nextTick();
      assert.equal(session.state, "configuring");
      if (acknowledged) agent.update({ sessionUpdate: "current_mode_update", currentModeId: "build" });
      else mock.timers.tick(30_000);
      await result;
      assert.equal(receipts, acknowledged ? 1 : 0);
      assert.equal(session.state, acknowledged ? "idle" : "lost");
      await session.stop();
    }
  } finally { mock.timers.reset(); }
});

test("latest spontaneous option state invalidates a stale owner comparison", async () => {
  const agent = new Agent();
  const mode = select("native-mode", "mode", "ask", "ask", "build");
  agent.opened.configOptions = [mode];
  let refreshed = 0;
  const session = agent.session({ onSettingsChanged: snapshot => {
    assert.equal(snapshot.options.mode, "build");
    refreshed++;
  } });
  await session.start(launch);
  agent.update({ sessionUpdate: "config_option_update", configOptions: [{ ...mode, currentValue: "build" }] });
  assert.equal(refreshed, 1);
  await assert.rejects(session.setOption("native-mode", "build", "ask", "actor"), { reason: "option_stale" });
  assert.equal(agent.requests.length, 2);
  await session.stop();
});

test("permission return is rechecked against a single safe offer and the exact active turn", async () => {
  const agent = new Agent();
  let signal: AbortSignal | undefined;
  const wait = Promise.withResolvers<{ outcome: "selected"; optionId: string }>();
  const session = agent.session({ holdPermission(request, abort) {
    signal = abort;
    return request.grantSafe ? wait.promise : { outcome: "selected", optionId: "once" };
  } });
  await session.start(launch);
  const turn = session.prompt("go");
  const allow = { optionId: "once", kind: "allow_once" };
  assert.deepEqual(await agent.permission([allow, allow, rejectOnce]), rejected);
  const pending = agent.permission([allow, rejectOnce]);
  await session.cancel();
  assert.equal(signal?.reason, "cancelled");
  wait.resolve({ outcome: "selected", optionId: "once" });
  assert.deepEqual(await pending, cancelled);
  await session.stop();
  await turn;
});

test("startup replays only observations for the verified session and idle updates replace them", async () => {
  const agent = new Agent();
  const events: unknown[] = [];
  const session = agent.session({ onObservation(kind) {
    events.push([kind, session.observations[kind]]);
    if (kind === "title") throw new Error("local hook failure");
  }, onUpdate: update => events.push(update) });
  agent.script["session/new"] = () => {
    agent.update(commands("foreign"), "foreign-session");
    agent.update(commands("first"));
    agent.update({ sessionUpdate: "session_info_update", title: "First title" });
    agent.update({ sessionUpdate: "plan", entries: [{ content: "Build", status: "in_progress" }] });
    agent.update({ sessionUpdate: "tool_call", toolCallId: "not-buffered" });
    agent.update({ sessionUpdate: "config_option_update", configOptions: [select("premature", "mode", "ask", "ask")] });
    agent.update({ sessionUpdate: "usage_update", used: 80, size: 100 });
    agent.update(commands("Latest"));
    assert.deepEqual(events, []);
    assert.deepEqual(session.observations, { commands: [] });
    return { sessionId };
  };
  await session.start(launch);
  assert.deepEqual(events, [
    ["commands", [{ name: "first", description: "" }]], ["title", "First title"],
    ["plan", [{ content: "Build", status: "in_progress" }]], ["usage", { used: 80, size: 100 }],
    ["commands", [{ name: "Latest", description: "" }]],
  ]);
  assert.deepEqual(session.negotiated?.settings.options, []);
  agent.update(commands("wrong-session"), "foreign-session");
  assert.equal(session.observations.commands[0]?.name, "Latest");
  agent.update(commands());
  assert.deepEqual(events.at(-1), ["commands", []]);
  await session.stop();
  agent.update(commands("late"));
  assert.deepEqual(session.observations.commands, []);
});

test("failed startup and startup buffer overflow drop all buffered observations", async () => {
  for (const scenario of ["bad-identity", "later-failure", "count-limit", "entries-overflow", "bytes-overflow"]) {
    const agent = new Agent();
    let count = 0;
    const session = agent.session({ onObservation: () => { count++; } });
    agent.script["session/new"] = () => {
      agent.update(commands("early"));
      if (scenario === "count-limit" || scenario === "entries-overflow") {
        for (let i = 0; i < 6; i++) agent.update(commands(`early-${i}`));
        if (scenario === "entries-overflow") agent.update(commands("overflow"));
      }
      if (scenario === "bytes-overflow") {
        agent.update({ sessionUpdate: "session_info_update", title: "x".repeat(25 * 1024) });
        agent.update({ sessionUpdate: "usage_update", used: 80, size: 100, _meta: { padding: "x".repeat(25 * 1024) } });
      }
      agent.update(commands("latest"));
      return scenario === "bad-identity" ? {} : { sessionId };
    };
    const start = session.start({ ...launch, ...(scenario === "later-failure" ? { model: "unsupported" } : {}) });
    if (scenario === "bad-identity" || scenario === "later-failure") {
      await assert.rejects(start, { reason: scenario === "bad-identity" ? "invalid_session_identity" : "option_not_advertised" });
    } else {
      await start;
    }
    assert.equal(count, scenario === "count-limit" ? 8 : 0);
    assert.deepEqual(session.observations.commands.map(({ name }) => name), scenario === "count-limit" ? ["latest"] : []);
    if (session.state === "idle") {
      agent.update(commands("recovered"));
      assert.equal(session.observations.commands[0]?.name, "recovered");
    }
    await session.stop();
  }
});

test("a single exact choice is accepted once for the current prompting session", async () => {
  const agent = new Agent();
  const heard: AcpQuestionRequest[] = [];
  const answer = Promise.withResolvers<AcpQuestionOutcome>();
  const session = agent.session({ async holdQuestion(request, signal) {
    assert.equal(signal.aborted, false);
    heard.push(request);
    return answer.promise;
  } });
  await session.start(launch);
  assert.equal(session.negotiated?.question_form, true);
  assert.deepEqual(agent.requests[0]?.params, { protocolVersion: 1, clientCapabilities: {
    fs: { readTextFile: false, writeTextFile: false }, terminal: false, elicitation: { form: {} },
  } });
  assert.deepEqual(await agent.question(), decline);
  const turn = session.prompt("go");
  assert.deepEqual(await agent.question({ sessionId: "foreign-session" }), decline);
  const exact = agent.question({ message: "\x1b[31mHow much detail?\x1b[0m", requestedSchema: questionSchema({
    type: "string", title: "Detail", description: "The level of detail", enum: ["brief", "夏夏夏"], maxLength: 5,
  }) });
  assert.deepEqual(heard, [{ requestId: 456, sessionId, message: "How much detail?", field: {
    name: "detail", title: "Detail", description: "The level of detail", choices: ["brief", "夏夏夏"], maxBytes: 1024, maxChars: 5,
  } }]);
  assert.ok(Object.isFrozen(heard[0]?.field.choices));
  assert.deepEqual(await agent.question(), decline); // An in-flight duplicate cannot create a second card.
  answer.resolve({ action: "accept", value: "夏夏夏" });
  assert.deepEqual(await exact, { action: "accept", content: { detail: "夏夏夏" } });
  assert.deepEqual(await agent.question(), decline); // Reusing an answered id cannot answer twice.
  assert.equal(heard.length, 1);
  agent.promptReply.resolve({ stopReason: "end_turn" });
  await turn;
  assert.deepEqual(await agent.question({}, 457), decline);
  await session.stop();
});

test("single-select oneOf and tool-linked questions keep the const as the only answer", async () => {
  const agent = new Agent();
  const heard: AcpQuestionRequest[] = [];
  let answer: AcpQuestionOutcome = { action: "accept", value: "Full detail" };
  const session = agent.session({ async holdQuestion(request) { heard.push(request); return answer; } });
  await session.start(launch);
  const turn = session.prompt("go");
  const choice = { toolCallId: "call-7", requestedSchema: questionSchema({
    type: "string", oneOf: [{ const: "brief", title: "Brief" }, { const: "full", title: "Full detail" }],
  }) };
  // A title is a label, never an acceptable value.
  assert.deepEqual(await agent.question(choice, 1), decline);
  assert.deepEqual(heard[0]?.field, { name: "detail", maxBytes: 1024, choices: ["brief", "full"], choiceTitles: ["Brief", "Full detail"] });
  answer = { action: "accept", value: "full" };
  assert.deepEqual(await agent.question(choice, 2), { action: "accept", content: { detail: "full" } });
  await session.stop();
  await turn;
});

test("unsupported schemas, tool-linked and secret forms decline without an owner hold", async () => {
  const agent = new Agent();
  let held = 0;
  const session = agent.session({ async holdQuestion() { held++; return { action: "accept", value: "bad" }; } });
  await session.start(launch);
  const turn = session.prompt("go");
  const valid = questionSchema({ type: "string" });
  const schemas = [
    null, { ...valid, required: [] }, { ...valid, required: ["other"] },
    { ...valid, properties: { ...valid.properties, second: { type: "string" } } },
    ...[
      { type: "object" }, { type: "array", items: { type: "string" } }, { type: "string", format: "password" },
      { type: "string", default: "unsafe" }, { type: "string", title: "API key" }, { type: "string", pattern: ".*" },
      { type: "string", oneOf: [{ const: "a", description: "extra" }] }, { type: "string", oneOf: [{ const: "a" }, { const: "a" }] },
      { type: "string", oneOf: [{ const: "a" }], enum: ["a"] }, { type: "string", minLength: 9, maxLength: 8 },
      { type: "string", minLength: 2, enum: ["夏夏", "夏"] },
      { type: "string", minLength: 2, oneOf: [{ const: "夏夏" }, { const: "夏" }] },
      { type: "string", maxLength: 3, enum: ["夏夏", "abcd"] },
      { type: "string", maxLength: 3, oneOf: [{ const: "夏夏" }, { const: "abcd" }] },
      { type: "string", maxLength: 342, enum: ["夏夏", "夏".repeat(342)] },
      { type: "string", maxLength: 0 },
      { type: "string", maxLength: 1.25 }, { type: "string", enum: ["x", "x"] },
      { type: "string", enum: Array.from({ length: 9 }, (_, i) => String(i)) },
    ].map(questionSchema),
  ];
  for (const [index, overrides] of [
    ...schemas.map(requestedSchema => ({ requestedSchema })),
    { toolCallId: "not a safe id" }, { approval: true }, { mode: "url", url: "https://example.invalid/" }, { message: "Enter your password" },
  ].entries()) assert.deepEqual(await agent.question(overrides, index), decline);
  assert.equal(held, 0);
  await session.stop();
  await turn;
});

test("answers are revalidated; decline and expiry never synthesize content", async () => {
  const agent = new Agent();
  const heard: AcpQuestionRequest[] = [];
  let answer: AcpQuestionOutcome = { action: "decline" };
  const session = agent.session({ async holdQuestion(request) { heard.push(request); return answer; } });
  await session.start(launch);
  const turn = session.prompt("go");
  const text = { requestedSchema: questionSchema({ type: "string" }) };
  assert.deepEqual(await agent.question(text, 1), decline);
  answer = { action: "cancel" }; // The holder signals its two-minute expiry via cancel.
  assert.deepEqual(await agent.question(text, 2), cancelQuestion);
  answer = { action: "accept", value: "not offered" };
  assert.deepEqual(await agent.question({}, 3), decline);
  assert.deepEqual(await agent.question({ requestedSchema: questionSchema({ type: "string", maxLength: 5 }) }, 4), decline);
  for (const [index, value] of ["", "\uD800", "夏".repeat(342)].entries()) {
    answer = { action: "accept", value };
    assert.deepEqual(await agent.question(text, 5 + index), decline);
  }
  for (const [index, value] of ["   ", "  yes 夏  "].entries()) {
    answer = { action: "accept", value };
    assert.deepEqual(await agent.question(text, 8 + index), { action: "accept", content: { detail: value } });
  }
  const bounded = { requestedSchema: questionSchema({ type: "string", minLength: 2, maxLength: 3 }) };
  for (const [index, value] of ["夏", "🌿", "abcd"].entries()) {
    answer = { action: "accept", value };
    assert.deepEqual(await agent.question(bounded, 10 + index), decline);
  }
  assert.deepEqual(heard.at(-1)?.field, { name: "detail", maxBytes: 1024, minChars: 2, maxChars: 3 });
  for (const [index, value] of ["夏夏", "夏夏夏", "🌿夏夏"].entries()) {
    answer = { action: "accept", value };
    assert.deepEqual(await agent.question(bounded, 13 + index), { action: "accept", content: { detail: value } });
  }
  await session.stop();
  await turn;
});

test("turn abort or end releases a held question and ignores a late acceptance", async () => {
  for (const finish of ["cancelled", "turn_ended", "transport_lost", "session_stopped"]) {
    const agent = new Agent();
    const answer = Promise.withResolvers<AcpQuestionOutcome>();
    let signal: AbortSignal | undefined;
    const session = agent.session({ holdQuestion(_, abort) { signal = abort; return answer.promise; } });
    await session.start(launch);
    const turn = session.prompt("go");
    const question = agent.question();
    if (finish === "cancelled") {
      assert.equal(await session.cancel(), true);
      agent.promptReply.resolve({ stopReason: "cancelled" });
    } else if (finish === "turn_ended") {
      agent.promptReply.resolve({ stopReason: "end_turn" });
    } else if (finish === "transport_lost") {
      agent.loss();
    } else {
      await session.stop();
    }
    await turn;
    assert.equal(signal?.reason, finish);
    answer.resolve({ action: "accept", value: "brief" });
    assert.deepEqual(await question, cancelQuestion);
    await session.stop();
  }
});

test("no hook and worker runs never advertise or hold forms", async () => {
  for (const worker of [false, true]) {
    const agent = new Agent();
    const binding = { task: "T-1", run: "R-1", actor: "agent" as const, root: "/fake", initialSha256: "a".repeat(64) };
    const options = worker ? { ...launch, binding } : launch;
    let held = 0;
    const session = agent.session(worker ? { async holdQuestion() { held++; return { action: "decline" }; } } : {}, options);
    await session.start(options);
    assert.equal(session.negotiated?.question_form, false);
    assert.deepEqual(agent.requests[0]?.params, { protocolVersion: 1, clientCapabilities: {
      fs: { readTextFile: false, writeTextFile: false }, terminal: false,
    } });
    const turn = session.prompt("go");
    assert.deepEqual(await agent.question(), decline);
    assert.equal(held, 0);
    await session.stop();
    await turn;
  }
});
