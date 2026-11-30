import { statSync } from "node:fs";
import { resolve } from "node:path";
import type { ExtensionUIContext, SessionManager } from "@earendil-works/pi-coding-agent";
import { matchesKey } from "@earendil-works/pi-tui";
import { buildIsRunning } from "../build/cleanup.ts";
import { listSessions, loadSession } from "../build/session-store.ts";
import type { BuildSessionRecord } from "../build/types.ts";
import type { CodeHandoff, CodeHandoffRequest } from "./code-handoff.ts";
import { getCodeCloneSeed, getCodeForkChoices, getCodeForkSeed, readCodeImportSeed } from "./code-copies.ts";
import { canTakeOver, type TakeoverUI } from "./takeover.ts";

interface Options {
  dataRoot: string;
  current: BuildSessionRecord;
  manager: () => SessionManager;
  ui: () => Pick<ExtensionUIContext, "select" | "confirm" | "notify" | "onTerminalInput">;
  busy: () => boolean;
  handoff: CodeHandoff;
}

export function createCodeCommands(options: Options): (text: string) => boolean {
  const { current, dataRoot } = options;
  let pending = false;
  const eligible = (record: BuildSessionRecord) => record.harness !== "acp" && record.trustedCode === true && record.id !== current.id
    && !record.cleaned && !!record.sessionFile && statSync(record.sessionFile, { throwIfNoEntry: false })?.isFile();
  return text => {
    const match = /^\/(new|resume|fork|clone|import)(?:\s+([\s\S]*))?$/.exec(text.trim());
    if (!match) return false;
    const ui = options.ui();
    if (pending || options.busy()) {
      ui.notify("Wait for the current Code action to finish before switching sessions.", "warning");
      return true;
    }
    pending = true;
    const [, cmd, arg] = match;
    let stopWatching: (() => void) | undefined;
    // Let the terminal clear the submitted command before opening a picker.
    void Promise.resolve().then(async () => {
      let request: CodeHandoffRequest;
      if (cmd === "resume") {
        let id = arg;
        if (!id) {
          const choices = new Map<string, string>();
          for (const record of listSessions(dataRoot)) {
            try {
              if (!eligible(record)) continue;
              const live = await buildIsRunning(dataRoot, record);
              if (live && !await canTakeOver(dataRoot, record)) continue;
              const title = (record.title ?? record.name).replace(/[\x00-\x1f\x7f-\x9f]/g, " ").slice(0, 100);
              choices.set(`${record.id} · ${title}${live ? " · running in the app" : ""}`, record.id);
            } catch { /* One inaccessible session should not hide the rest. */ }
          }
          if (!choices.size) { ui.notify("No available Code sessions to resume.", "info"); return; }
          const selected = await ui.select("Resume a Code session", [...choices.keys()]);
          id = selected === undefined ? undefined : choices.get(selected);
          if (!id) return;
        }
        // Re-read after selection; the handoff verifies the target again before switching.
        const target = loadSession(dataRoot, id);
        if (!eligible(target)) throw new Error(`${id} is not an available Code session.`);
        request = { kind: "resume", id };
        if (await buildIsRunning(dataRoot, target)) {
          const cancel = new AbortController();
          stopWatching = ui.onTerminalInput(data => {
            if (!matchesKey(data, "ctrl+c") && !matchesKey(data, "ctrl+d")) return;
            cancel.abort();
            return { consume: true };
          });
          const takeover: TakeoverUI = {
            cancelled: cancel.signal,
            say: line => ui.notify(line, "info"),
            async decide(work) {
              const wait = "Wait for it to finish", stop = "Stop now and open here", leave = "Leave it running";
              const picked = await ui.select(`Code ${target.id} is working in the app: ${work.join(", ")}`, [wait, stop, leave],
                { signal: cancel.signal });
              return picked === wait ? "wait" : picked === stop ? "stop" : "leave";
            },
          };
          request = { ...request, takeover };
        }
      } else if (cmd === "import") {
        if (!arg) throw new Error("Usage: /import <path.jsonl>");
        const path = resolve(current.worktree, arg.replace(/^(['"])([\s\S]*)\1$/, "$2"));
        if (!await ui.confirm("Import into a new Code session?", path)) return;
        request = { kind: "new", seed: await readCodeImportSeed(path) };
      } else {
        if (arg) throw new Error(`Usage: /${cmd}`);
        if (cmd === "fork") {
          const manager = options.manager();
          const choices = getCodeForkChoices(manager);
          if (!choices.length) { ui.notify("No user messages to fork before.", "info"); return; }
          const labels = choices.map((choice, index) => `${index + 1}. ${choice.text.replace(/\s+/g, " ").slice(0, 120)}`);
          const selected = await ui.select("Fork conversation before this message", labels);
          const choice = selected === undefined ? undefined : choices[labels.indexOf(selected)];
          if (!choice) return;
          const { seed, selectedText } = getCodeForkSeed(manager, choice.id);
          request = { kind: "new", seed, draft: selectedText };
        } else if (cmd === "clone") {
          request = { kind: "new", seed: getCodeCloneSeed(options.manager()) };
        } else {
          request = { kind: "new" };
        }
      }
      if (options.busy()) throw new Error("Code became busy; wait for it to finish before switching sessions.");
      await options.handoff(request);
    }).catch((error: unknown) => ui.notify(error instanceof Error ? error.message : String(error), "error"))
      .finally(() => { stopWatching?.(); pending = false; });
    return true;
  };
}
