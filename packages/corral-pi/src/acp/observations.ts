import { stripVTControlCharacters } from "node:util";
import { SESSION_PART_MAX } from "../bridge/protocol.ts";
import { obj, type Obj } from "./options.ts";
import { cutBytes } from "./shape.ts";

type Command = Readonly<{ name: string; description: string; hint?: string }>;
type Step = Readonly<{ content: string; status: "pending" | "in_progress" | "completed"; priority?: string }>;
type Usage = Readonly<{ used: number; size: number; cost?: Readonly<{ amount: number; currency: string }> }>;
export interface AcpObservations {
  readonly commands: readonly Command[];
  readonly plan?: readonly Step[];
  readonly title?: string;
  readonly usage?: Usage;
}
export type AcpObservationKind = keyof AcpObservations;

const noCommands: readonly Command[] = Object.freeze([]);
export const EMPTY_OBSERVATIONS: AcpObservations = Object.freeze({ commands: noCommands });
const unsafeName = /[\s\p{Cc}\p{Cf}]/u;

function cleanLine(text: string, max: number): string {
  return cutBytes(stripVTControlCharacters(text).toWellFormed()
    .replace(/[\t\r\n\u0085\u2028\u2029]+/gu, " ").replace(/[\p{Cc}\p{Cf}]/gu, "").trim(), max);
}

function commands(value: unknown): readonly Command[] {
  if (!Array.isArray(value) || value.length > 200) return noCommands;
  const entries = value.map(obj);
  const counts = new Map<string, number>();
  for (const entry of entries) {
    if (!entry || typeof entry.name !== "string") return noCommands;
    counts.set(entry.name, (counts.get(entry.name) ?? 0) + 1);
  }
  const catalog: Command[] = [];
  for (const entry of entries) {
    const { name, description, input } = entry ?? {};
    if (typeof name !== "string" || !name || !name.isWellFormed() || name.startsWith("/") || unsafeName.test(name) || counts.get(name) !== 1) continue;
    const hint = obj(input)?.hint;
    if (typeof description !== "string" || (input != null && typeof hint !== "string")) return noCommands;
    catalog.push(Object.freeze({ name, description: cleanLine(description, 512),
      ...(typeof hint === "string" ? { hint: cleanLine(hint, 512) } : {}) }));
  }
  // Include the host row tags and reply envelope in the same limit. Never offer
  // a truncated catalog, which could leave consumers with an inconsistent list.
  const reply = { commands: catalog.map(({ name, description, hint }) => ({ name, description, source: "host", args_hint: hint })) };
  return Buffer.byteLength(JSON.stringify(reply)) <= SESSION_PART_MAX ? Object.freeze(catalog) : noCommands;
}

function plan(value: unknown): readonly Step[] | undefined {
  if (!Array.isArray(value) || value.length > 100) return;
  const steps: Step[] = [];
  for (const item of value) {
    const { content, status, priority } = obj(item) ?? {};
    if (typeof content !== "string" || (status !== "pending" && status !== "in_progress" && status !== "completed") ||
        (priority != null && typeof priority !== "string")) return;
    steps.push(Object.freeze({ content: cleanLine(content, 500), status,
      ...(typeof priority === "string" ? { priority: cleanLine(priority, 32) } : {}) }));
  }
  return Object.freeze(steps);
}

function usage(update: Obj): Usage | undefined {
  const { used, size } = update;
  if (typeof used !== "number" || !Number.isSafeInteger(used) || used < 0 ||
      typeof size !== "number" || !Number.isSafeInteger(size) || size <= 0) return;
  const { amount, currency } = obj(update.cost) ?? {};
  const cost = typeof amount === "number" && Number.isFinite(amount) && amount >= 0 &&
    typeof currency === "string" && /^[A-Za-z]{1,8}$/.test(currency) ? Object.freeze({ amount, currency }) : undefined;
  return Object.freeze({ used, size, ...(cost ? { cost } : {}) });
}

export function observationKind(sessionUpdate: unknown): AcpObservationKind | undefined {
  switch (sessionUpdate) {
    case "available_commands_update": return "commands";
    case "plan": return "plan";
    case "session_info_update": return "title";
    case "usage_update": return "usage";
  }
}

/** The update replaces exactly one fact, including explicit empty or malformed replacements. */
export function replaceObservation(previous: AcpObservations, kind: AcpObservationKind, update: Obj): AcpObservations {
  const next = { ...previous };
  switch (kind) {
    case "commands": next.commands = commands(update.availableCommands); break;
    case "plan": {
      const steps = plan(update.entries);
      if (steps) next.plan = steps;
      else delete next.plan;
      break;
    }
    case "title": {
      const title = typeof update.title === "string" ? cleanLine(update.title, 512) : "";
      if (title) next.title = title;
      else delete next.title;
      break;
    }
    case "usage": {
      const latest = usage(update);
      if (latest) next.usage = latest;
      else delete next.usage;
      break;
    }
  }
  return Object.freeze(next);
}
