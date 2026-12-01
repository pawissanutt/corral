import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { ResolvedProfile } from "../../src/host/resolved-profile.ts";
import type { BuildProfile } from "../../src/build/types.ts";

export function resolvedProfile(overrides: Partial<ResolvedProfile> = {}): ResolvedProfile {
  return { v: 1, name: "demo", extends: null, harness: "pi", kind: "pi", model: null, effort: null, mode: null,
    args: [], fallback: null, service_tier: null, description: null, config: null, digest: "1".repeat(64), ...overrides };
}

export function delegatingProfile(profiles: readonly BuildProfile[] = []): ResolvedProfile {
  return resolvedProfile({ config: { name: "fixture", mcp: { servers: {} }, delegation: {
    children: profiles.map(({ name, model, effort, serviceTier, description }) => ({ name, model,
      effort: effort ?? null, service_tier: serviceTier ?? null, description: description ?? null })),
    default_child: null, review_child: null, mode: "standard", routes: [],
  } } });
}

/** Offline config-only CLI fixture; project policy stays live across gate and landing checks. */
export function writeConfigEngine(root: string): string {
  const path = join(root, "corral-next");
  writeFileSync(path, `#!${process.execPath}
import { readFileSync } from "node:fs";
const [rootFlag, root, command, subcommand, key, json] = process.argv.slice(2);
if (rootFlag !== "--root") process.exit(2);
if (command === "profiles" && subcommand === "resolve" && key === "--startup") {
  console.log("null");
} else if (command === "config" && subcommand === "get" && json === "--json") {
  const data = Bun.TOML.parse(readFileSync(root + "/.corral-next/corral.toml", "utf8"));
  const value = key.split(".").reduce((table, part) => table?.[part.replaceAll('"', '')], data);
  console.log(JSON.stringify(value ?? null));
} else process.exit(2);
`, { mode: 0o700 });
  return path;
}

interface EngineReply {
  readonly result?: unknown;
  readonly stdout?: string;
  readonly bytes?: readonly number[];
  readonly stderr?: string;
  readonly code?: number;
}

export interface FakeEngine {
  readonly path: string;
  /** The complete argv of each invocation, including global flags. */
  calls(): string[][];
}

/** An executable engine fixture. Reply keys are a command ("done") or subcommand ("artifact add"). */
export function writeFakeEngine(directory: string, replies: Readonly<Record<string, EngineReply>> = {}): FakeEngine {
  const path = join(directory, "corral-next");
  const log = join(directory, "engine-argv.jsonl");
  writeFileSync(path, `#!${process.execPath}
import { appendFileSync } from "node:fs";
const argv = process.argv.slice(2);
appendFileSync(${JSON.stringify(log)}, JSON.stringify(argv) + "\\n");
let i = 0;
while (i < argv.length) {
  if (argv[i] === "--root") i += 2;
  else if (argv[i] === "--json") i++;
  else break;
}
const command = argv[i];
const subcommand = command + " " + argv[i + 1];
const replies = ${JSON.stringify(replies)};
const reply = Object.hasOwn(replies, subcommand) ? replies[subcommand]
  : Object.hasOwn(replies, command) ? replies[command] : {};
if (reply.stderr !== undefined) process.stderr.write(reply.stderr);
if (reply.bytes !== undefined) process.stdout.write(Buffer.from(reply.bytes));
else if (reply.stdout !== undefined) process.stdout.write(reply.stdout);
else if ((reply.code ?? 0) === 0) {
  process.stdout.write(JSON.stringify(reply.result ?? (command === "list" || subcommand === "artifact list" ? [] : {})) + "\\n");
}
process.exitCode = reply.code ?? 0;
`, { mode: 0o700 });
  return { path, calls: () => existsSync(log)
    ? readFileSync(log, "utf8").trimEnd().split("\n").map((line) => JSON.parse(line) as string[]) : [] };
}
