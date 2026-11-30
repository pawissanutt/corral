import { basename } from "node:path";
import type { HostIdentity } from "../roles/types.ts";
import type { SettingsControl, WorkspaceSettings } from "../ui/settings-view.ts";
import { readingPreferences, readPersonalPreferences, savePersonalPreference, type PersonalPreferences } from "./preferences.ts";
import { listStartupModels } from "./startup-model.ts";
import { readWorkspaceStartup, saveWorkspaceStartup, type WorkspaceStartup } from "./startup-preference.ts";

const workspaceIO = { readWorkspaceStartup, saveWorkspaceStartup, listStartupModels };

interface SettingsSource {
  readonly modelsPath?: string;
  readonly io?: typeof workspaceIO;
  /** Where personal preferences live (tests); the process environment by default. */
  readonly env?: NodeJS.ProcessEnv;
}

/** Owner-only callbacks. These are not tools and never change a live session's model. */
export function terminalSettings(role: HostIdentity["role"], root: string | undefined, corral: string,
  { modelsPath, io = workspaceIO, env = process.env }: SettingsSource = {}): SettingsControl {
  let startup: WorkspaceStartup | undefined;
  let bareModel: string | null | undefined;
  let generation = 0;
  const canSetStartup = role === "assistant" || role === "build";
  const personalStartup = root === undefined && role === "build";
  const choices = () => io.listStartupModels({ modelsPath });
  return {
    async read() {
      const reading = ++generation;
      const personal = readPersonalPreferences(env);
      let workspace: WorkspaceSettings;
      if (!canSetStartup) {
        workspace = { editable: false, reason: "This session's model is assigned by its profile." };
      } else if (personalStartup) {
        bareModel = personal.startupModel;
        workspace = { editable: true, name: "Personal · outside a workspace", startupModel: bareModel };
      } else if (!root || !corral) {
        workspace = { editable: false, reason: "No Corral workspace is connected." };
      } else {
        startup = undefined;
        try {
          const loaded = await io.readWorkspaceStartup(root, corral);
          if (reading === generation) startup = loaded;
          workspace = { editable: true, name: basename(root) || root, startupModel: loaded.model };
        } catch (error) {
          workspace = { editable: false, reason: error instanceof Error ? error.message : "Cannot read the workspace startup model." };
        }
      }
      return { personal, reading: readingPreferences(personal), workspace };
    },
    listStartupModels: choices,
    async setStartupModel(selector) {
      // Capture the selection's revision before any await. Reopening Settings may fetch a newer one.
      const expected = startup, expectedBare = bareModel, saving = generation;
      if (!canSetStartup || (personalStartup ? expectedBare === undefined : !root || expected === undefined)) {
        throw new Error("The startup model is not editable here. Reopen Settings to try again.");
      }
      if (selector !== null && !(await choices()).some(model => model.selector === selector)) {
        throw new Error("This model is not available for new sessions here. Sign in or choose another model.");
      }
      if (personalStartup) {
        if (readPersonalPreferences(env).startupModel !== expectedBare) throw new Error("The startup model changed elsewhere; reopen Settings.");
        savePersonalPreference("startupModel", selector, env);
        if (saving === generation) bareModel = selector;
      } else if (root && expected) {
        const saved = await io.saveWorkspaceStartup(root, corral, expected, selector);
        if (saving === generation && startup === expected) startup = saved;
      }
    },
    async setPersonal(patch) {
      if (patch.appearance !== undefined) savePersonalPreference("appearance", patch.appearance, env);
      if (patch.density !== undefined) savePersonalPreference("density", patch.density, env);
      if (patch.motion !== undefined) savePersonalPreference("motion", patch.motion, env);
      if (patch.bell !== undefined) savePersonalPreference("bell", patch.bell, env);
    },
    async setLook(look, saved) {
      // Each changed field is its own personal file; workspace and daemon configuration are never written. A failed
      // write puts back the files this Apply already wrote, so "Not saved" leaves the saved look as it was.
      const writes: (() => void)[] = [], undo: (() => void)[] = [];
      const change = <K extends "appearance" | "markdown" | "reviewCues" | "phrases">(key: K, next: PersonalPreferences[K], before: PersonalPreferences[K]) => {
        writes.push(() => savePersonalPreference(key, next, env));
        undo.push(() => savePersonalPreference(key, before, env));
      };
      if (look.appearance !== saved.appearance) change("appearance", look.appearance, saved.appearance);
      if (look.reading.markdown !== saved.reading.markdown) change("markdown", look.reading.markdown, saved.reading.markdown);
      const cues = (on: boolean) => on ? "on" as const : "off" as const;
      if (look.reading.reviewCues !== saved.reading.reviewCues) change("reviewCues", cues(look.reading.reviewCues), cues(saved.reading.reviewCues));
      const phrases = look.reading.phrases;
      if (phrases.length !== saved.reading.phrases.length || phrases.some((phrase, i) => phrase !== saved.reading.phrases[i])) {
        change("phrases", [...phrases], [...saved.reading.phrases]);
      }
      let done = 0;
      try {
        for (const write of writes) { write(); done++; }
      } catch (error) {
        for (const restore of undo.slice(0, done).reverse()) {
          try { restore(); } catch { /* report the original failure */ }
        }
        throw error;
      }
    },
  };
}
