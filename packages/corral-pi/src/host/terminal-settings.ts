import { basename } from "node:path";
import type { HostIdentity } from "../roles/types.ts";
import type { SettingsControl, WorkspaceSettings } from "../ui/settings-view.ts";
import {
  personalPreferenceState, readingPreferences, readPersonalPreferences, restorePersonalPreferenceState, savePersonalPreference,
  type PersonalPreferences,
} from "./preferences.ts";
import { listStartupModels } from "./startup-model.ts";
import { listWorkspaceStartup, readWorkspaceStartup, saveWorkspaceStartup, type WorkspaceStartup } from "./startup-preference.ts";

const workspaceIO = { readWorkspaceStartup, saveWorkspaceStartup, listWorkspaceStartup, listStartupModels };

interface SettingsSource {
  readonly modelsPath?: string;
  readonly io?: typeof workspaceIO;
  /** Where personal preferences live (tests); the process environment by default. */
  readonly env?: NodeJS.ProcessEnv;
  /** Writes one personal preference file (tests inject failures); `savePersonalPreference` by default. */
  readonly save?: typeof savePersonalPreference;
}

/** Owner-only callbacks. These are not tools and never change a live session's model. */
export function terminalSettings(role: HostIdentity["role"], root: string | undefined, corral: string,
  { modelsPath, io = workspaceIO, env = process.env, save = savePersonalPreference }: SettingsSource = {}): SettingsControl {
  let startup: WorkspaceStartup | undefined;
  let bareModel: string | null | undefined;
  let generation = 0;
  const canSetStartup = role === "assistant" || role === "build";
  const personalStartup = root === undefined && role === "build";
  const choices = () => root && corral ? io.listWorkspaceStartup(root, corral).then(profiles => profiles.map(profile => {
    const slash = profile.model?.indexOf("/") ?? -1;
    return { selector: profile.name, title: profile.name, provider: slash > 0 ? profile.model!.slice(0, slash) : "",
      id: slash > 0 ? profile.model!.slice(slash + 1) : profile.model ?? "", label: [profile.description, profile.effort].filter(Boolean).join(" · ") };
  })) : io.listStartupModels({ modelsPath });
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
          const connected = { editable: true, name: basename(root) || root, startupModel: loaded.profile, kind: "profile" } as const;
          workspace = connected;
        } catch (error) {
          workspace = { editable: false, reason: error instanceof Error ? error.message : "Cannot read the workspace startup profile." };
        }
      }
      return { personal, reading: readingPreferences(personal), workspace };
    },
    listStartupModels: choices,
    async setStartupModel(selector) {
      // Capture the selection's revision before any await. Reopening Settings may fetch a newer one.
      const expected = startup, expectedBare = bareModel, saving = generation;
      if (!canSetStartup || (personalStartup ? expectedBare === undefined : !root || expected === undefined)) {
        throw new Error("The startup choice is not editable here. Reopen Settings to try again.");
      }
      if (selector !== null && !(await choices()).some(model => model.selector === selector)) {
        throw new Error(root ? "This profile is not available for new sessions here. Choose another profile."
          : "This model is not available for new sessions here. Sign in or choose another model.");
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
      // Each changed field is its own personal file; workspace and daemon configuration are never written. Every file
      // this Apply changes is captured exactly first (bytes, including values this build reads as a fallback, or
      // absence); a failed write puts each back, so "Not saved" leaves the stored preferences as they were.
      type LookKey = "appearance" | "markdown" | "reviewCues" | "phrases";
      const writes: { key: LookKey; write: () => void }[] = [];
      const change = <K extends LookKey>(key: K, next: PersonalPreferences[K]) => {
        writes.push({ key, write: () => save(key, next, env) });
      };
      if (look.appearance !== saved.appearance) change("appearance", look.appearance);
      if (look.reading.markdown !== saved.reading.markdown) change("markdown", look.reading.markdown);
      if (look.reading.reviewCues !== saved.reading.reviewCues) change("reviewCues", look.reading.reviewCues ? "on" : "off");
      const phrases = look.reading.phrases;
      if (phrases.length !== saved.reading.phrases.length || phrases.some((phrase, i) => phrase !== saved.reading.phrases[i])) {
        change("phrases", [...phrases]);
      }
      // Rejects before any write when a file's state could not be put back.
      const before = writes.map(({ key }) => personalPreferenceState(key, env));
      let started = 0;
      try {
        for (const { write } of writes) { started++; write(); }
      } catch (error) {
        for (let i = started - 1; i >= 0; i--) {
          try { restorePersonalPreferenceState(writes[i]!.key, before[i]!, env); } catch { /* report the original failure */ }
        }
        throw error;
      }
    },
  };
}
