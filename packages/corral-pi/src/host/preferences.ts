import { randomUUID } from "node:crypto";
import { closeSync, constants, fstatSync, lstatSync, mkdirSync, openSync, readSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { corralPiRoot } from "../auth/paths.ts";
import { isProviderId } from "../auth/providers.ts";
import { isAppearance, type Appearance, type Bell, type Density, type Motion } from "../ui/appearance.ts";
import { effectivePhrases, PHRASE_LIMIT, phraseEntry } from "../ui/reading-marks.ts";
import { isMarkdownStyle, type MarkdownStyle, type ReadingPreferences } from "../ui/reading-theme.ts";

export interface PersonalPreferences {
  readonly appearance: Appearance;
  readonly density: Density;
  readonly motion: Motion;
  readonly bell: Bell;
  /** Only for a Build started outside a Corral workspace. */
  readonly startupModel: string | null;
  /** Reading: Quiet or Colorful Markdown. */
  readonly markdown: MarkdownStyle;
  readonly reviewCues: "on" | "off";
  /** Personal phrases, as read tolerantly: the effective list. */
  readonly phrases: readonly string[];
}

export const DEFAULT_PERSONAL_PREFERENCES: PersonalPreferences = {
  appearance: "dark", density: "comfortable", motion: "animate", bell: "off", startupModel: null,
  markdown: "colorful", reviewCues: "on", phrases: [],
};

const keys = ["appearance", "density", "motion", "bell", "startupModel", "markdown", "reviewCues", "phrases"] as const;
type Preference = typeof keys[number];
const FILE_LIMIT = 1024;
/** 32 phrases of up to 64 scalars, each up to 4 bytes and JSON-escaped (`\uXXXX`, 6 bytes per UTF-16 unit). */
const PHRASES_LIMIT = 32 * 1024;

/** The reading options saved preferences give the workbench. */
export function readingPreferences(saved: PersonalPreferences): ReadingPreferences {
  return { markdown: saved.markdown, reviewCues: saved.reviewCues === "on", phrases: saved.phrases };
}

function valid(key: Preference, value: unknown): boolean {
  switch (key) {
    case "appearance": return isAppearance(value);
    case "density": return value === "comfortable" || value === "compact";
    case "motion": return value === "animate" || value === "still";
    case "bell": case "reviewCues": return value === "on" || value === "off";
    case "markdown": return isMarkdownStyle(value);
    // Saving needs an editor-valid list; reading is tolerant (readPersonalPreferences).
    case "phrases": return Array.isArray(value) && value.length <= PHRASE_LIMIT && value.every(entry => phraseEntry(entry) === entry)
      && effectivePhrases(value).length === value.length;
    case "startupModel": {
      if (value === null) return true;
      if (typeof value !== "string" || Buffer.byteLength(value) > 256 || /[\s\p{Cc}]/u.test(value)) return false;
      const slash = value.indexOf("/");
      return slash > 0 && slash < value.length - 1 && isProviderId(value.slice(0, slash));
    }
  }
}

function readPreference(dir: string, key: Preference): unknown {
  const fd = openSync(join(dir, `${key}.json`), constants.O_RDONLY | constants.O_NONBLOCK | constants.O_NOFOLLOW);
  try {
    const stat = fstatSync(fd);
    const limit = key === "phrases" ? PHRASES_LIMIT : FILE_LIMIT;
    if (!stat.isFile() || stat.size > limit) return undefined;
    const bytes = Buffer.alloc(limit + 1);
    let count = 0;
    while (count < bytes.length) {
      const n = readSync(fd, bytes, count, bytes.length - count, null);
      if (n === 0) break;
      count += n;
    }
    return count <= limit ? JSON.parse(bytes.subarray(0, count).toString("utf8")) : undefined;
  } finally { closeSync(fd); }
}

function preferencesDir(env: NodeJS.ProcessEnv): string {
  return join(corralPiRoot(env), "preferences");
}

/** Bad or missing local preferences cannot stop a launch; never read from a special file. */
export function readPersonalPreferences(env = process.env): PersonalPreferences {
  const saved = { ...DEFAULT_PERSONAL_PREFERENCES };
  try {
    const dir = preferencesDir(env);
    if (!lstatSync(dir).isDirectory()) return saved;
    for (const key of keys) {
      try {
        const value = readPreference(dir, key);
        if (key === "phrases") Object.assign(saved, { phrases: effectivePhrases(value) });
        else if (valid(key, value)) Object.assign(saved, { [key]: value });
        // A palette this build does not know (a newer catalog's) renders as System; the file is left as saved.
        else if (key === "appearance" && typeof value === "string") Object.assign(saved, { appearance: "system" });
      } catch { /* leave the built-in presentation default */ }
    }
  } catch { /* missing or unavailable personal directory */ }
  return saved;
}

/** A preference file's exact state before a write: absent, or its bytes as stored (including values this build ignores). */
export type PreferenceFileState = { readonly kind: "absent" } | { readonly kind: "file"; readonly bytes: Buffer };
const STATE_LIMIT = 64 * 1024;

/**
 * The exact state of `key`'s file, so a failed multi-file save can put it back. Rejects (before anything is written)
 * when the path is not a bounded regular file, since that state could not be restored.
 */
export function personalPreferenceState(key: Preference, env = process.env): PreferenceFileState {
  const path = join(preferencesDir(env), `${key}.json`);
  let fd: number;
  try {
    fd = openSync(path, constants.O_RDONLY | constants.O_NONBLOCK | constants.O_NOFOLLOW);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return { kind: "absent" };
    throw new Error(`The ${key} preference is not a regular file`, { cause: error });
  }
  try {
    const stat = fstatSync(fd);
    if (!stat.isFile() || stat.size > STATE_LIMIT) throw new Error(`The ${key} preference is not a small regular file`);
    const bytes = Buffer.alloc(stat.size);
    let count = 0;
    while (count < bytes.length) {
      const n = readSync(fd, bytes, count, bytes.length - count, null);
      if (n === 0) break;
      count += n;
    }
    return { kind: "file", bytes: bytes.subarray(0, count) };
  } finally { closeSync(fd); }
}

/** Put `key`'s file back to `state` exactly: the same bytes (atomically), or no file. */
export function restorePersonalPreferenceState(key: Preference, state: PreferenceFileState, env = process.env): void {
  const dir = preferencesDir(env), path = join(dir, `${key}.json`);
  if (state.kind === "absent") { rmSync(path, { force: true }); return; }
  const temporary = join(dir, `.${randomUUID()}.tmp`);
  try {
    writeFileSync(temporary, state.bytes, { mode: 0o600, flag: "wx" });
    renameSync(temporary, path);
  } catch (error) {
    try { rmSync(temporary, { force: true }); } catch { /* preserve the original error */ }
    throw error;
  }
}

/** Independent atomic files avoid losing changes to unrelated keys made by another Pi host. */
export function savePersonalPreference<K extends Preference>(key: K, value: PersonalPreferences[K], env = process.env): void {
  if (!keys.includes(key) || !valid(key, value)) throw new Error("Invalid Corral Pi preference");
  const dir = preferencesDir(env);
  mkdirSync(dir, { mode: 0o700, recursive: true });
  if (!lstatSync(dir).isDirectory()) throw new Error("Corral Pi preferences path is not a directory");
  const temporary = join(dir, `.${randomUUID()}.tmp`);
  try {
    writeFileSync(temporary, `${JSON.stringify(value)}\n`, { mode: 0o600, flag: "wx" });
    renameSync(temporary, join(dir, `${key}.json`));
  } catch (error) {
    try { rmSync(temporary, { force: true }); } catch { /* preserve the original save error */ }
    throw error;
  }
}
