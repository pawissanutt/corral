import { execFile } from "node:child_process";
import { resolve as absolute } from "node:path";
import { z } from "zod";
import { requirePiProfile, resolveProfile, type ResolvedProfile } from "./resolved-profile.ts";

const revision = z.string().regex(/^(?:missing|[0-9a-f]{64})$/u);
const profileName = z.string().min(1).refine(value => !/[\0\r\n]/u.test(value));
const preference = z.object({ revision, profile: profileName.nullable() });
const profiles = z.object({ profiles: z.array(z.object({
  name: profileName, model: z.string().nullable(), effort: z.string().nullable(), description: z.string().nullable(),
})) });
export type WorkspaceStartup = z.infer<typeof preference>;

function publicError(action: "read" | "write" | "list", stderr: string): string {
  // Never return raw child output (even for a different or older executable).
  switch (stderr.trim()) {
    case "error: Saved configuration changed. Reload it before saving.":
    case "error: configuration is being saved; reload and try again":
      return "Workspace startup settings changed or are being saved. Reload and try again.";
    default:
      return action === "read" ? "Could not read the workspace startup profile."
        : action === "list" ? "Could not list workspace startup profiles."
        : "Could not save the workspace startup profile. Reload before trying again.";
  }
}

async function run<S extends z.ZodType>(root: string, corral: string, action: "read" | "write" | "list", schema: S, input?: string): Promise<z.infer<S>> {
  if (!root || !corral) throw new Error("No Corral workspace is connected.");
  const cwd = absolute(root);
  const stdout = await new Promise<string>((resolve, reject) => {
    try {
      const child = execFile(corral, ["--root", cwd, "pi-startup", action], {
        cwd, shell: false, encoding: "utf8", timeout: 5_000, killSignal: "SIGKILL", maxBuffer: 32 * 1024 * 1024,
      }, (error, output, stderr) => {
        if (error) reject(new Error(publicError(action, stderr)));
        else resolve(output);
      });
      // Early CLI failure can close stdin while the request is being written.
      child.stdin?.on("error", () => {});
      child.stdin?.end(input);
    } catch {
      reject(new Error(publicError(action, "")));
    }
  });
  try { return schema.parse(JSON.parse(stdout)); }
  catch { throw new Error(publicError(action, "")); }
}

export function readWorkspaceStartup(root: string, corral: string): Promise<WorkspaceStartup> {
  return run(root, corral, "read", preference);
}

export async function listWorkspaceStartup(root: string, corral: string) {
  return (await run(root, corral, "list", profiles)).profiles;
}

export async function saveWorkspaceStartup(root: string, corral: string, expected: WorkspaceStartup, profile: string | null): Promise<WorkspaceStartup> {
  if (!revision.safeParse(expected.revision).success) throw new Error("Reload the workspace startup profile before saving.");
  if (!profileName.nullable().safeParse(profile).success) throw new Error("Invalid workspace startup profile.");
  return run(root, corral, "write", preference, JSON.stringify({ revision: expected.revision, profile }));
}

/** Undefined falls back to a model only; null means the owner cancelled startup. */
export async function pickWorkspaceStartup(root: string, corral: string): Promise<ResolvedProfile | null | undefined> {
  if (!root || !corral) return undefined;
  const [profiles, baseline] = await Promise.all([
    listWorkspaceStartup(root, corral).catch(() => []),
    readWorkspaceStartup(root, corral).catch(() => undefined),
  ]);
  if (!profiles.length) return undefined;
  const { pickStartupModel } = await import("./startup-picker.ts");
  const picked = await pickStartupModel(profiles.map(profile => ({
    selector: profile.name, label: [profile.model, profile.effort, profile.description].filter(Boolean).join(" · "),
    savable: baseline?.profile === null,
  })), "Choose a startup profile", "workspace", "profiles");
  if (!picked) return null;
  const profile = requirePiProfile(resolveProfile(corral, root, { name: picked.model.selector }));
  if (picked.save && baseline) await saveWorkspaceStartup(root, corral, baseline, picked.model.selector);
  return profile;
}
