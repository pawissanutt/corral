import { type AcpSessionSettings } from "./options.ts";
import { AcpSession, AcpSessionError, type AcpSessionConnect } from "./session.ts";
import { readProbeSpec } from "./spec.ts";
import { AcpTransport } from "./transport.ts";

const failures = [
  "invalid_spec", "startup_timeout", "startup_failed", "agent_rejected", "protocol_version",
  "invalid_session_identity", "option_not_advertised", "option_unverified", "transport_lost", "cleanup_unconfirmed",
  "mode_withdrawn", "model_withdrawn", "effort_withdrawn",
] as const;
type Failure = (typeof failures)[number];
export type AcpProbeOutcome = { status: "ok"; settings: AcpSessionSettings } | { status: "error"; reason: Failure };
const errorOutcome = (reason: Failure): AcpProbeOutcome => ({ status: "error", reason });

/** The daemon owns the private spec and scratch directory and holds stdin open. */
export async function probeAcp(path: string, signal: AbortSignal, connect: AcpSessionConnect = (options, callbacks) => {
  // No workspace/task authority or other Corral runtime wiring in the scratch peer.
  const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith("CORRAL_")));
  return AcpTransport.start({ ...options, env }, callbacks);
}): Promise<AcpProbeOutcome> {
  let spec;
  try { spec = readProbeSpec(path); } catch { return errorOutcome("invalid_spec"); }
  if (signal.aborted) return errorOutcome("transport_lost");
  const session = new AcpSession({}, connect);
  const stop = () => { void session.stop().catch(() => {}); };
  signal.addEventListener("abort", stop, { once: true });
  let result: AcpProbeOutcome;
  try {
    const [command, ...args] = spec.argv;
    if (!command) throw new AcpSessionError("startup_failed");
    await session.start({ command, args, cwd: spec.cwd, ...spec.options });
    const settings = session.negotiated?.settings;
    result = session.state === "idle" && settings ? { status: "ok", settings } : errorOutcome("transport_lost");
  } catch (error) {
    const reason = error instanceof AcpSessionError ? failures.find(code => code === error.reason) : undefined;
    result = errorOutcome(signal.aborted ? "transport_lost" : reason ?? "startup_failed");
  } finally {
    try { await session.stop(); }
    catch { result = errorOutcome("cleanup_unconfirmed"); }
    signal.removeEventListener("abort", stop);
  }
  return signal.aborted && result.status === "ok" ? errorOutcome("transport_lost") : result;
}

export async function runAcpProbe(path: string): Promise<void> {
  const stdin = process.stdin;
  if (stdin.isTTY) {
    process.stdout.write(JSON.stringify(errorOutcome("invalid_spec")) + "\n");
    return;
  }
  const controller = new AbortController();
  const disconnect = () => controller.abort();
  stdin.on("end", disconnect).on("close", disconnect).on("data", disconnect).on("error", disconnect);
  process.on("SIGTERM", disconnect).on("SIGINT", disconnect);
  try {
    if (stdin.readableEnded || stdin.destroyed) disconnect();
    process.stdout.write(JSON.stringify(await probeAcp(path, controller.signal)) + "\n");
  } finally {
    stdin.off("end", disconnect).off("close", disconnect).off("data", disconnect).off("error", disconnect).pause();
    process.off("SIGTERM", disconnect).off("SIGINT", disconnect);
  }
}
