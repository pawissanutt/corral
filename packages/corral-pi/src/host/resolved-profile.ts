import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { z } from "zod";

const nullableString = z.string().nullable();
const sha256 = z.string().regex(/^[0-9a-f]{64}$/u);
const selector = z.string().regex(/^[^/\s]+\/[^\s\p{Cc}]+$/u);
const child = z.strictObject({
  name: z.string(), model: nullableString, effort: nullableString, service_tier: nullableString, description: nullableString,
});
const delegation = z.strictObject({
  children: z.array(child), default_child: nullableString, review_child: nullableString,
  mode: z.enum(["standard", "proactive"]),
  routes: z.array(z.strictObject({
    match: z.string(), kind: z.enum(["explore", "slice"]), profile: z.string(),
    strategy: z.enum(["when_delegating", "prefer_child"]),
  })),
});
export const ResolvedProfileSchema = z.strictObject({
  v: z.literal(1), name: z.string(), extends: nullableString,
  harness: z.string(), harness_digest: sha256.optional(), kind: z.enum(["pi", "acp", "command"]),
  model: nullableString, effort: nullableString, mode: nullableString, args: z.array(z.string()),
  fallback: z.array(selector).nullable(), service_tier: nullableString, description: nullableString,
  config: z.object({
    name: z.string(), mcp: z.strictObject({ servers: z.record(z.string(), z.unknown()) }), delegation: delegation.nullable(),
  }).catchall(z.unknown()).nullable(),
  digest: sha256,
});
export type ResolvedProfile = z.infer<typeof ResolvedProfileSchema>;

export const PROFILE_WORKSPACE_REQUIRED = "Profile resolution needs corral-next in a Corral workspace";

export function readProfileFile(path: string): ResolvedProfile {
  try { return ResolvedProfileSchema.parse(JSON.parse(readFileSync(path, "utf8"))); }
  catch { throw new Error("Could not read the resolved profile file."); }
}

function jsonCommand(corral: string, root: string, args: readonly string[]): unknown {
  const cwd = resolve(root);
  return JSON.parse(execFileSync(corral, ["--root", cwd, ...args], {
    cwd, shell: false, encoding: "utf8", timeout: 5_000, killSignal: "SIGKILL", maxBuffer: 32 * 1024 * 1024,
    stdio: ["ignore", "pipe", "pipe"],
  }));
}

function unavailable(error: unknown): boolean {
  const code = (error as NodeJS.ErrnoException | undefined)?.code;
  return code === "ENOENT" || code === "EACCES" || code === "ENOTDIR";
}

export function resolveProfile(corral: string, root: string,
  pick: { name: string } | { startup: "terminal" | "build" | "ask" }): ResolvedProfile | null {
  const explicit = "name" in pick;
  if (!corral || !root) {
    if (explicit) throw new Error(PROFILE_WORKSPACE_REQUIRED);
    return null;
  }
  try {
    const selection = explicit ? (pick.name.startsWith("-") ? ["--json", "--", pick.name] : [pick.name, "--json"])
      : ["--startup", pick.startup, "--json"];
    const value = jsonCommand(corral, root, ["profiles", "resolve", ...selection]);
    return explicit ? ResolvedProfileSchema.parse(value) : ResolvedProfileSchema.nullable().parse(value);
  } catch (error) {
    // Never surface stderr or JSON errors: configuration and CLI output may contain secrets.
    if (unavailable(error)) {
      if (explicit) throw new Error(PROFILE_WORKSPACE_REQUIRED);
      process.stderr.write(`corral-pi: ${PROFILE_WORKSPACE_REQUIRED}; starting without a profile.\n`);
      return null;
    }
    throw new Error(explicit ? "Could not resolve the requested workspace profile." : "Could not resolve the workspace startup profile.");
  }
}

export function corralConfigValue(corral: string, root: string, key: string): unknown {
  try { return jsonCommand(corral, root, ["config", "get", key, "--json"]); }
  catch (error) {
    if (unavailable(error)) throw new Error(PROFILE_WORKSPACE_REQUIRED);
    throw new Error("Could not read the merged Corral configuration.");
  }
}

export function profileSettings(profile: ResolvedProfile | null | undefined): Record<string, unknown> {
  if (!profile?.config) return {};
  const { name: _name, delegation: _delegation, ...settings } = profile.config;
  return settings;
}

export function profileFlags(profile: ResolvedProfile | null | undefined) {
  return {
    model: profile?.model ?? undefined, effort: profile?.effort ?? undefined, args: profile?.args ?? [],
    ...(profile?.fallback?.length ? { fallback: profile.fallback } : {}),
    ...(profile?.fallback?.length === 0 ? { "no-fallback": true } : {}),
  };
}

export function launchProfileFile(path: string): ResolvedProfile {
  return requirePiProfile(readProfileFile(path));
}

export function requirePiProfile<T extends ResolvedProfile | null | undefined>(profile: T): T {
  if (profile && profile.kind !== "pi") throw new Error(`Profile ${JSON.stringify(profile.name)} does not use a Pi harness`);
  return profile;
}
