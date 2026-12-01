import { createHash, randomUUID, timingSafeEqual } from "node:crypto";
import { join } from "node:path";

import { EventLog } from "../bridge/events.ts";
import { BRIDGE_VERSION, BridgeRefusal, SESSION_PART_MAX, type SubmitResult } from "../bridge/protocol.ts";
import { startBridge, type BridgeServer } from "../bridge/server.ts";
import { RemoteRegistry } from "../host/remote/registry.ts";
import { clipText, cursorOffset, fingerprintPart, fitRows, jsonBytes, parseCursor, partCursor } from "../host/remote/state.ts";
import { AcpInputs } from "./input.ts";
import { ACP_INPUT_MAX_BYTES, AcpJournal } from "./journal.ts";
import { actorId, recordableId } from "./options.ts";
import { AcpPermissions, registerAcpPermissions } from "./permissions.ts";
import { AcpQuestions } from "./questions.ts";
import { AcpSession, AcpSessionError } from "./session.ts";
import { INITIAL_INPUT_PREFIX, readHostSpec } from "./spec.ts";
import { workerEnvironment } from "./transport.ts";
import { AcpLive, acpState, type AcpHostStatus } from "./state.ts";

function unavailable(reason: string): never {
  throw new BridgeRefusal("acp_unavailable", reason);
}

/** Run one owned ACP child behind a private v2 bridge until it is stopped or lost. */
export async function runAcpHost(specPath: string, profilePath?: string): Promise<void> {
  const spec = readHostSpec(specPath, profilePath);
  // A bound worker is a trusted local harness, not a sandbox. The spec reader
  // rejects other task roles and binding on attended Build/Code.
  const binding = spec.binding;
  const attended = spec.interaction === "attended";
  const textFiles = attended && !binding && (spec.role === "build" || spec.role === "code");
  const workerEnv = binding && workerEnvironment(binding, process.env);
  const initialId = binding && INITIAL_INPUT_PREFIX + binding.run;
  if (!binding && spec.sessionId.startsWith("B-") && !spec.checkout) {
    throw new Error("ACP Build and Code require an approved checkout");
  }
  const events = new EventLog();
  const instance = spec.instanceId ?? randomUUID();
  const identity = {
    harness: "acp",
    session_id: spec.sessionId,
    role: spec.role,
    profile: spec.profile,
    pid: process.pid,
    instance_id: instance,
  };
  const [command, ...args] = spec.argv;
  if (command === undefined) throw new Error("invalid ACP host executable");
  let status: AcpHostStatus = "starting";
  const readStatus = (): AcpHostStatus => status;
  let journal: AcpJournal | undefined;
  let inputs: AcpInputs | undefined;
  let changes: ReturnType<typeof import("./checkout.ts").acpCheckoutChanges> | undefined;
  let planRevision = 0;
  const stopped = Promise.withResolvers<"stopping" | "lost">();
  const end = (reason: "stopping" | "lost") => {
    if (status === "stopping" || status === "lost") return;
    status = reason;
    permissions.close(reason === "lost" ? "agent_lost" : "shutdown");
    questions.close();
    changes?.close();
    inputs?.halt();
    live.changed();
    events.emit(reason === "lost" ? "host_lost" : "shutdown", identity);
    stopped.resolve(reason);
  };
  const shutdown = () => end("stopping");
  const session: AcpSession = new AcpSession({
    // Startup reports its own redacted reason. Do not let generic loss win the
    // startup race and hide an unsupported option or rejected negotiation.
    onLoss: () => { if (readStatus() === "ready" && !negotiating) end("lost"); },
    onUpdate: update => inputs?.update(update),
    onTextLimit: () => inputs?.update({ kind: "text", text: "\n\n[ACP text omitted at the turn limit]" }),
    holdPermission: (request, signal) => permissions.hold(request, signal),
    holdQuestion: (request, signal) => questions.hold(request, signal),
    onObservation: kind => {
      if (kind === "plan") planRevision++;
      if (kind === "commands" || kind === "plan") live.partChanged(kind);
      else live.changed();
    },
    onOptionChanged: (receipt, snapshot) => {
      if (!journal) throw new Error("ACP journal missing");
      journal.optionChanged(receipt, snapshot);
    },
    onSettingsChanged: snapshot => {
      if (!journal) throw new Error("ACP journal missing");
      journal.settingsChanged(snapshot);
      // Session publishes the snapshot after the synchronous audit succeeds.
      queueMicrotask(() => live.changed());
    },
  });
  const open = () => {
    const turn = inputs?.permissionTurn;
    const sessionId = session.negotiated?.agent_session_id;
    if (status === "ready" && turn !== undefined && sessionId !== undefined) return { turn, sessionId };
  };
  const permissions: AcpPermissions = new AcpPermissions({
    generation: identity.instance_id, harness: spec.harness, attended: spec.interaction === "attended", open,
    audit: receipt => {
      if (!journal) throw new Error("ACP journal missing");
      journal.permissionDecision(receipt);
    },
    changed: () => live.changed(),
    fault: () => end("lost"),
  });
  const questions = new AcpQuestions({ generation: instance, attended, open, changed: () => live.changed() });
  const hasOptions = () => Boolean(session.negotiated?.settings.options.length);
  const state = () => acpState({ status, turn: inputs?.turn ?? 0, activity: inputs?.activity,
    queue: inputs?.queue() ?? [], canQueue: inputs?.canQueue ?? false, storageFull: inputs?.storageFull ?? false,
    lastError: inputs?.lastError, negotiated: session.negotiated,
    offeredCards: permissions.supported, cards: [...permissions.briefs(), ...questions.briefs()], permissionReceipts: permissions.receipts(),
    observations: session.observations, attended, changesAvailable: changes?.available === true, textFiles,
    configuring: session.state === "configuring", optionIdle: inputs?.optionIdle ?? false,
    waitingInitial: Boolean(binding && !inputs?.initialAdmitted),
    bound: Boolean(binding), promptImage: session.negotiated?.prompt_image === true });
  const live = new AcpLive(state, () => inputs?.open);
  const capabilities = () => ({
    input: status === "ready" && inputs?.acceptsOwner === true && !inputs.storageFull && session.state !== "configuring",
    cards: status === "ready" && permissions.supported,
    commands: status === "ready",
    plan: status === "ready",
    changes: status === "ready" && attended && changes?.available === true,
    questions: status === "ready" && attended && session.negotiated?.question_form === true,
    text_attachment: status === "ready" && textFiles,
    acp_option: status === "ready" && hasOptions(),
    cancel: status === "ready" && (!binding || inputs?.initialAdmitted === true),
    shutdown: status === "starting" || status === "ready",
    // Transcript/receipts are durable; the host event rings aren't.
    durable_replay: false,
  });
  const acp = () => ({ load_session: session.loadSessionAvailable, options: session.negotiated?.options ?? {} });
  let bridge: BridgeServer | undefined;
  let checkout: Awaited<ReturnType<typeof import("./checkout.ts").prepareAcpCheckout>> | undefined;
  let cwd = spec.cwd;
  let mayHaveLaunchedWriter = false;
  let negotiating = false;
  const startAgent = async () => {
    negotiating = true;
    try {
      mayHaveLaunchedWriter = true;
      await session.start({ command, args, cwd, ...spec.options, ...(binding ? { binding, env: workerEnv } : {}) });
    } catch (error) {
      if (error instanceof AcpSessionError) {
        if (!binding && error.reason === "executable_unavailable") mayHaveLaunchedWriter = false;
        throw error;
      }
      throw new Error("ACP session startup failed");
    } finally { negotiating = false; }
  };

  const stopSignals = ["SIGINT", "SIGTERM", "SIGHUP"] as const;
  for (const signal of stopSignals) process.on(signal, shutdown);
  try {
    try {
      bridge = await startBridge({ path: spec.socket, sessionId: spec.sessionId, events, refuseExistingSocket: true });
    } catch {
      throw new Error("could not reserve private ACP socket");
    }
    if (status !== "starting") return;
    const { acpCheckoutChanges, prepareAcpCheckout, refuseAcpCheckoutChanges } = await import("./checkout.ts");
    if (spec.checkout) {
      // Standalone spec support does not confer permission to run a managed Build/Code.
      // This path owns checkout preparation; the provider must never select it.
      checkout = await prepareAcpCheckout(spec);
      cwd = checkout.cwd;
      if (attended && checkout.changes) {
        changes = acpCheckoutChanges(checkout.changes, () => {
          live.partChanged("changes");
          live.changed();
        });
      }
    }

    // A previous journal is retained read-only. The host has no resume or writer
    // takeover authority, even if `loadSession` is later advertised by the agent.
    try { journal = AcpJournal.create({ ...spec, cwd }, identity); }
    catch { throw new Error("could not create a fresh private ACP session journal"); }
    if (readStatus() !== "starting") return;
    const audit = journal;
    const input = inputs = new AcpInputs(audit, session, live, () => end("lost"), initialId, join(spec.dir, "runtime"), textFiles);
    const markReady = () => {
      const negotiated = session.negotiated;
      if (session.state !== "idle" || !negotiated) throw new Error("ACP session negotiation missing");
      try { audit.ready(negotiated); }
      catch { throw new Error("could not persist ACP session negotiation"); }
      input.enable();
      status = "ready";
      live.changed();
      events.emit("ready", identity);
    };
    const remote = new RemoteRegistry();
    if (binding && initialId && spec.activationToken) {
      const token = Buffer.from(spec.activationToken, "hex");
      const identify = (values: Record<string, unknown>, submit: boolean) => {
        const { input_id, instance_id, activation_token } = values;
        if (input_id !== initialId || instance_id !== instance || typeof activation_token !== "string" ||
            !/^[0-9a-f]{64}$/.test(activation_token) || !timingSafeEqual(token, Buffer.from(activation_token, "hex")) ||
            Object.keys(values).some(key => !["input_id", "instance_id", "activation_token", ...(submit ? ["text"] : [])].includes(key))) {
          throw new BridgeRefusal("initial_binding_mismatch", "The ACP worker activation did not match this host");
        }
      };
      const result = (outcome: SubmitResult) => ({ request_id: initialId, input: initialId, ...outcome });
      let claimed = false;
      let settled: SubmitResult | undefined;
      const view = (): SubmitResult => {
        if (!claimed) return { disposition: "rejected", reason: "initial_not_received" };
        const receipt = audit.receipt(initialId);
        if (receipt?.status === "delivery_unknown" || settled?.disposition === "started" && readStatus() !== "ready") {
          return { disposition: "pending", reason: "delivery_unknown" };
        }
        return settled ?? { disposition: "pending", reason: "initial_in_progress" };
      };
      remote.register({ name: "acp_worker_initial_status", parse: values => identify(values, false), run: () => result(view()) });
      remote.register({ name: "acp_worker_initial", parse: values => {
        identify(values, true);
        return values.text;
      }, run: async value => {
        if (typeof value !== "string" || !value.trim() || !value.isWellFormed()) {
          return result({ disposition: "rejected", reason: "invalid_input" });
        }
        if (Buffer.byteLength(value) > ACP_INPUT_MAX_BYTES || Buffer.byteLength(JSON.stringify(value)) > ACP_INPUT_MAX_BYTES) {
          return result({ disposition: "rejected", reason: "input_too_large" });
        }
        if (createHash("sha256").update(value).digest("hex") !== binding.initialSha256) {
          return result({ disposition: "rejected", reason: "input_id_conflict" });
        }
        if (claimed) return result(view());
        if (readStatus() !== "ready") return result({ disposition: "rejected", reason: "host_not_ready" });
        claimed = true;
        // A successful private activation is the launcher's post-commit signal.
        // Admit durably before any agent code can execute in the workspace.
        try { audit.accept(initialId, value, "dispatch"); }
        catch {
          settled = { disposition: "pending", reason: "delivery_unknown" };
          setImmediate(() => end("lost"));
          return result(settled);
        }
        try { await startAgent(); }
        catch (error) {
          settled = { disposition: "rejected", reason: error instanceof AcpSessionError ? error.reason : "startup_failed" };
          setImmediate(() => end("lost"));
          return result(settled);
        }
        if (readStatus() !== "ready") return result({ disposition: "rejected", reason: "host_not_ready" });
        try {
          markReady();
          settled = await input.startInitial(value);
        } catch {
          settled = { disposition: "pending", reason: "delivery_unknown" };
          setImmediate(() => end("lost"));
        }
        return result(view());
      } });
    }
    registerAcpPermissions(remote, permissions, questions);
    if (changes) changes.register(remote, () => status === "ready");
    else refuseAcpCheckoutChanges(remote);
    registerAcpObservations(remote, session, () => status === "ready", () => planRevision);
    remote.register({ name: "acp_option", parse: args => {
      const { config_id, value, expected_value, device } = args;
      if (!recordableId(config_id) || !recordableId(value) || !recordableId(expected_value) || !actorId(device)) {
        throw new BridgeRefusal("option_invalid", "Expected an ACP option ID, new value, expected value, and owner device");
      }
      return { config_id, value, expected_value, device };
    }, run: async ({ config_id, value, expected_value, device }) => {
      if (status !== "ready") throw new BridgeRefusal("host_not_ready", "The ACP host is not ready");
      if (!input.optionIdle) throw new BridgeRefusal("option_busy", "ACP options can only be changed when idle");
      try {
        const pending = session.setOption(config_id, value, expected_value, device);
        live.changed();
        await pending;
        const settings = session.negotiated?.settings;
        if (!settings) throw new BridgeRefusal("option_unverified", "ACP option result could not be verified");
        return settings;
      } catch (error) {
        if (error instanceof AcpSessionError) throw new BridgeRefusal(error.reason, error.message);
        if (error instanceof BridgeRefusal) throw error;
        throw new BridgeRefusal("option_unverified", "ACP option result could not be verified");
      } finally { live.changed(); }
    } });
    live.changed();
    bridge.attach({
      hello: () => {
        if (status !== "ready") throw new BridgeRefusal(status, "the ACP host is not ready");
        return { protocol: BRIDGE_VERSION, ...identity, ...(checkout || binding ? { cwd, generation: instance } : {}),
          ...(binding ? { task: binding.task, run: binding.run, initial_admitted: input.initialAdmitted } : {}),
          capabilities: capabilities(), acp: acp() };
      },
      state: () => ({ ...identity, ...state(), status, last_seq: events.last, capabilities: capabilities(),
        ...(binding ? { initial_admitted: input.initialAdmitted } : {}) }),
      submit: async (value, requestId) => input.submit(value, requestId),
      answer: async () => unavailable("Use the exact ACP permission card; chat answers cannot grant permission"),
      pause: async () => unavailable("ACP pause is not supported"),
      resume: async () => unavailable("ACP resume requires verified writer release and is not enabled"),
      rewind: async () => unavailable("ACP rewind is not supported"),
      setModel: async () => unavailable("Use the negotiated ACP options instead of Pi model switching"),
      queueState: limit => input.queueState(limit),
      queueWithdraw: key => input.withdraw(key),
      cancel: turn => input.cancel(turn),
      // The bridge replies `shutting_down` as acceptance only. Wait for owned cleanup.
      shutdown,
    }, live, remote);

    let outcome;
    if (binding) {
      // This ready identity represents the private bridge only. No provider,
      // even startup negotiation, runs until the launch transaction commits.
      status = "ready";
      live.changed();
      outcome = await stopped.promise;
    } else {
      try { checkout?.reserveWriter(); }
      catch { throw new Error("could not reserve ACP checkout writer"); }
      outcome = await Promise.race([startAgent().then(() => "initialized" as const), stopped.promise]);
      if (outcome === "initialized") {
        if (readStatus() === "starting" && session.state === "idle") markReady();
        outcome = await stopped.promise;
      }
    }
    if (outcome === "lost") throw new Error("ACP subprocess or session lost");
  } finally {
    let cleanupError: Error | undefined;
    permissions.close(readStatus() === "lost" ? "agent_lost" : "shutdown");
    questions.close();
    changes?.close();
    inputs?.halt();
    try { await session.stop(); }
    catch { cleanupError = new Error("ACP subprocess cleanup could not be verified"); }
    try {
      await inputs?.settled();
      // Reaping the owned group says nothing about a vendor service or a writer
      // outside that group. Never automatically release a checkout exposed to ACP.
      if (!cleanupError && checkout && !mayHaveLaunchedWriter) {
        try { checkout.releaseUnusedWriter(); }
        catch { cleanupError = new Error("ACP checkout writer release could not be verified"); }
      }
      const stopped = readStatus() === "stopping" || (checkout && readStatus() === "starting");
      journal?.close(stopped && !cleanupError ? "stopped" : "lost", !mayHaveLaunchedWriter);
    } catch {
      cleanupError ??= new Error("ACP session journal could not be closed");
    } finally {
      try { checkout?.close(); }
      finally {
        try { await bridge?.close(); }
        finally { for (const signal of stopSignals) process.removeListener(signal, shutdown); }
      }
    }
    if (cleanupError) throw cleanupError;
  }
}

function registerAcpObservations(remote: RemoteRegistry, session: AcpSession, ready: () => boolean, revision: () => number) {
  const requireReady = () => { if (!ready()) unavailable("The ACP host is not ready"); };
  remote.register({ name: "commands", parse: requireReady, run: () => {
    const commands = session.observations.commands.map(({ name, description, hint }) => ({
      name, description, source: "host", ...(hint === undefined ? {} : { args_hint: hint }),
    }));
    const result = { commands };
    return jsonBytes(result) <= SESSION_PART_MAX ? result : { commands: [] };
  } });
  remote.register({ name: "plan", parse: ({ after }) => { requireReady(); return parseCursor(after); }, run: after => {
    const source = session.observations.plan;
    const first = { stale: false, history: [] };
    if (!source) {
      if (after !== undefined) throw new BridgeRefusal("stale_page", "The harness plan changed; read it again");
      return first;
    }
    const plan = { title: "Harness plan", revision: revision() };
    const steps = source.slice(0, 100).map(({ content, status }, i) => ({
      id: `harness-${i + 1}`, text: clipText(content, 500), state: status === "completed" ? "done" : status,
    }));
    const key = fingerprintPart(["plan", plan, steps]);
    const start = after === undefined ? 0 : cursorOffset(after, key);
    const available = SESSION_PART_MAX - jsonBytes({ ...first, plan: { ...plan, steps: [] } }) - 64;
    const page = fitRows(steps, start, 100, available);
    const end = start + page.length;
    return { ...first, plan: { ...plan, steps: page }, next: end < steps.length ? partCursor(key, end) : undefined };
  } });
}
