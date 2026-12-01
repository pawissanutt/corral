// This file is written by the local launcher, never by an app request. Do not
// interpolate argv or echo malformed spec values (they may be credentials).
import { closeSync, constants, fstatSync, lstatSync, openSync, readSync, readdirSync, realpathSync } from "node:fs";
import { basename, dirname, isAbsolute, normalize } from "node:path";
import { ResolvedProfileSchema, type ResolvedProfile } from "../host/resolved-profile.ts";

export type AcpRole = "build" | "code" | "worker" | "reviewer" | "automation";
export interface AcpCheckoutSpec {
  readonly workspace: string;
  readonly project?: string;
  readonly name?: string;
  readonly here: boolean;
  readonly corral?: string;
}
export interface AcpWorkerBinding {
  readonly task: string;
  readonly run: string;
  readonly root: string;
  readonly actor: "agent";
  readonly initialSha256: string;
}
export const INITIAL_INPUT_PREFIX = "initial:";
const hex256 = /^[0-9a-f]{64}$/;

export interface AcpHostSpec {
  readonly version: 1;
  readonly sessionId: string;
  readonly role: AcpRole;
  readonly cwd: string;
  readonly dir: string;
  readonly socket: string;
  readonly profile: string;
  readonly profileSnapshot?: ResolvedProfile;
  readonly harness?: string;
  readonly argv: readonly string[];
  readonly options: Readonly<{ mode?: string; model?: string; effort?: string }>;
  readonly interaction: "attended" | "unattended";
  readonly binding?: AcpWorkerBinding;
  readonly activationToken?: string;
  readonly checkout?: AcpCheckoutSpec;
  readonly instanceId?: string;
}

const bad = (): never => { throw new Error("invalid ACP host specification"); };
function object(value: unknown, keys: string[]): Record<string, unknown> {
  if (!value || typeof value !== "object" || Array.isArray(value) || Object.keys(value).some(k => !keys.includes(k))) return bad();
  return value as Record<string, unknown>;
}
function text(value: unknown, nonblank = true): string {
  if (typeof value !== "string" || value.includes("\0") || Buffer.byteLength(value) > 4096 || (nonblank && !value.trim())) return bad();
  return value;
}
function absolute(value: unknown): string {
  const path = text(value);
  if (!isAbsolute(path) || normalize(path) !== path) return bad();
  return path;
}
function privateDir(path: string): void {
  const st = lstatSync(path);
  if (!st.isDirectory() || st.uid !== process.getuid?.() || (st.mode & 0o7777) !== 0o700 || realpathSync(path) !== path) return bad();
}
function id(value: unknown): string {
  const result = text(value);
  if (!/^[a-zA-Z0-9][a-zA-Z0-9_.:-]{0,255}$/.test(result)) return bad();
  return result;
}

function readPrivateSpec(path: string): unknown {
  absolute(path);
  privateDir(dirname(path));
  const fd = openSync(path, constants.O_RDONLY | constants.O_NONBLOCK | constants.O_NOFOLLOW);
  try {
    const st = fstatSync(fd);
    const max = 1024 * 1024;
    if (!st.isFile() || st.nlink !== 1 || st.uid !== process.getuid?.() || (st.mode & 0o7777) !== 0o600 || st.size > max) return bad();
    const buf = Buffer.alloc(st.size + 1);
    let used = 0;
    while (used < buf.length) {
      const n = readSync(fd, buf, used, buf.length - used, null);
      if (!n) break;
      used += n;
    }
    if (used !== st.size) return bad();
    return JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(buf.subarray(0, used)));
  } finally { closeSync(fd); }
}

function launcherSettings(v: Record<string, unknown>): Pick<AcpHostSpec, "argv" | "options" | "profile" | "harness"> {
  if (!Array.isArray(v.argv) || !v.argv.length || v.argv.length > 32) return bad();
  const argv = Object.freeze(v.argv.map((arg, index) => text(arg, index === 0)));
  const opts = object(v.options, ['mode','model','effort']);
  const options = Object.freeze(Object.fromEntries(Object.entries(opts).map(([k,val]) => [k, text(val)])));
  return { argv, options, profile: text(v.profile), ...(v.harness === undefined ? {} : { harness: text(v.harness) }) };
}

export interface AcpProbeSpec extends Pick<AcpHostSpec, "argv" | "options" | "profile" | "harness" | "cwd" | "version"> {}

/** Probe specs only accept a dedicated, empty directory beside the private file. */
export function readProbeSpec(path: string): AcpProbeSpec {
  try {
    const v = object(readPrivateSpec(path), ['version','profile','harness','argv','options','cwd']);
    const cwd = absolute(v.cwd);
    if (v.version !== 1 || dirname(cwd) !== dirname(path)) return bad();
    privateDir(cwd);
    if (readdirSync(cwd).length !== 0) return bad();
    return Object.freeze({ version: 1, cwd, ...launcherSettings(v) });
  } catch { throw new Error('invalid ACP probe specification'); }
}

class UnavailableRole extends Error {}

export function readHostSpec(path: string, profilePath?: string): AcpHostSpec {
  try {
    const v = object(readPrivateSpec(path),
      ['version','sessionId','role','cwd','dir','socket','profile','harness','argv','options','interaction','binding','checkout','instanceId','activationToken']);
    const { role, interaction } = v;
    if (v.version !== 1 || (role !== 'build' && role !== 'code' && role !== 'worker' && role !== 'reviewer' && role !== 'automation') ||
      (interaction !== 'attended' && interaction !== 'unattended')) return bad();
    // Reject before starting a peer or exposing any checkout or workspace binding.
    if (role === 'reviewer') throw new UnavailableRole('ACP reviewer disabled: verified read-only candidate isolation and bound verdicts are unavailable');
    if (role === 'automation') throw new UnavailableRole('ACP automation disabled: role isolation, budget enforcement and activation receipts are unavailable');
    const dir = absolute(v.dir), socket = absolute(v.socket), cwd = absolute(v.cwd);
    if (dir !== dirname(path) || path === socket || !lstatSync(cwd).isDirectory()) return bad();
    privateDir(dirname(socket));
    let binding: AcpWorkerBinding | undefined;
    let activationToken: string | undefined;
    let instanceId: string | undefined;
    if (role === 'worker') {
      const b = object(v.binding, ['task','run','root','actor','initialSha256']);
      const root = absolute(b.root), run = id(b.run), initialSha256 = text(b.initialSha256);
      activationToken = text(v.activationToken);
      instanceId = text(v.instanceId);
      if (run.length + INITIAL_INPUT_PREFIX.length > 80 || b.actor !== 'agent' || !hex256.test(initialSha256) ||
          !hex256.test(activationToken) || !/^[A-Za-z0-9._:-]{1,80}$/.test(instanceId) ||
          realpathSync(root) !== root || !lstatSync(root).isDirectory() || realpathSync(cwd) !== cwd) return bad();
      binding = Object.freeze({ task: id(b.task), run, root, actor: b.actor, initialSha256 });
    } else if (v.binding !== undefined || v.activationToken !== undefined || interaction !== 'attended') return bad();
    const sessionId = id(v.sessionId);
    let checkout: AcpCheckoutSpec | undefined;
    if (v.checkout !== undefined) {
      const value = object(v.checkout, ['workspace','project','name','here','corral']);
      if ((role !== 'build' && role !== 'code') || typeof value.here !== 'boolean' || (role === 'code' && !value.here) ||
          !/^B-[a-z0-9]{1,32}$/.test(sessionId) || basename(dir) !== sessionId || basename(dirname(dir)) !== 'build') return bad();
      instanceId = text(v.instanceId);
      if (!/^[A-Za-z0-9._:-]{1,80}$/.test(instanceId)) return bad();
      const workspace = absolute(value.workspace);
      if (realpathSync(workspace) !== workspace || !lstatSync(workspace).isDirectory() || realpathSync(cwd) !== cwd) return bad();
      checkout = Object.freeze({ workspace, here: value.here,
        ...(value.project !== undefined ? { project: text(value.project) } : {}),
        ...(value.name !== undefined ? { name: text(value.name, false) } : {}),
        ...(value.corral !== undefined ? { corral: absolute(value.corral) } : {}) });
    } else if (role !== 'worker' && v.instanceId !== undefined) return bad();
    const settings = launcherSettings(v);
    let profileSnapshot: ResolvedProfile | undefined;
    if (profilePath !== undefined) {
      if (!checkout || dirname(profilePath) !== dir || profilePath === path || profilePath === socket) return bad();
      profileSnapshot = ResolvedProfileSchema.parse(readPrivateSpec(profilePath));
      if (profileSnapshot.kind !== 'acp' || profileSnapshot.name !== settings.profile ||
          (settings.harness !== undefined && profileSnapshot.harness !== settings.harness)) return bad();
    }
    return Object.freeze({ version: 1, sessionId, role, cwd, dir, socket, ...settings, interaction,
      ...(profileSnapshot ? { profileSnapshot } : {}),
      ...(binding ? {binding, activationToken, instanceId} : {}), ...(checkout ? {checkout, instanceId} : {}) });
  } catch (error) {
    if (error instanceof UnavailableRole) throw error;
    throw new Error('invalid ACP host specification: require an absolute, owner-private file and valid v1 fields');
  }
}
