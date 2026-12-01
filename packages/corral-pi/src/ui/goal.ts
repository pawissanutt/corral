import type { ExtensionAPI, ExtensionUIContext } from "@earendil-works/pi-coding-agent";
import { BridgeRefusal } from "../bridge/protocol.ts";
import type { GoalCommand, GoalCommandResult, GoalStatus } from "../host/goal.ts";
import { clipText } from "../host/remote/state.ts";

/** The one `/goal` command, typed in the pane or sent by the app as `session.goal`. */
export const GOAL_COMMAND = "goal";
export const GOAL_STATUS_KEY = "corral-goal";
export const GOAL_USAGE = "Use /goal [<objective> | set <text> | status | ready | pause | resume | clear | accept]";
export const GOAL_ARGS_HINT = "[<objective> | pause | resume | clear | accept]";
export const GOAL_DESCRIPTION = "Set, inspect or pause the session goal";
const GOAL_TEXT_MAX = 16 * 1024;

const WORDS = ["status", "ready", "pause", "resume", "clear", "accept"] as const;
type Word = typeof WORDS[number];
const WORD_HINTS: Readonly<Record<Word, string>> = {
  status: "Show the goal without a model call",
  ready: "Goal: this build is ready for my Finish decision",
  pause: "Stop automatic turns",
  resume: "Start another allowance of automatic turns",
  clear: "Remove the goal from future turns",
  accept: "Accept the presented completion claim",
};

/** Exact reserved words act; `set <text>` escapes them; any other text sets the objective verbatim. */
export function parseGoalCommand(args: string): GoalCommand {
  if (typeof args !== "string" || Buffer.byteLength(args) > GOAL_TEXT_MAX) throw new BridgeRefusal("bad_input", GOAL_USAGE);
  const text = args.trim();
  if (text === "") return { action: "status" };
  if ((WORDS as readonly string[]).includes(text)) return { action: text as Word };
  const set = /^set(?:[ \t\r\n]+([\s\S]*))?$/.exec(text);
  const objective = set ? set[1]?.trim() ?? "" : text;
  if (!objective) throw new BridgeRefusal("bad_input", GOAL_USAGE);
  return { action: "set", objective };
}

export function goalCompletions(prefix: string) {
  const items = WORDS.filter(word => word.startsWith(prefix.trim())).map(word => ({ value: word, label: word, description: WORD_HINTS[word] }));
  return items.length ? items : null;
}

/** Mirrors corral_protocol::session_state::GoalBrief; absent while there is no goal. */
export interface GoalBrief {
  state: "active" | "waiting" | "paused" | "met";
  objective: string;
  reason?: string;
  completion?: "verified" | "owner_accepted";
  attempts: number;
  limit: number;
}

export function goalBrief(status: GoalStatus): GoalBrief | undefined {
  if (status.state === "absent") return;
  const reason = status.reason ? clipText(status.reason, 256) : undefined;
  return {
    state: status.state, objective: clipText(status.objective ?? "", 512),
    ...(reason ? { reason } : {}),
    ...(status.state === "met" && status.completion
      ? { completion: status.completion === "verified" ? "verified" as const : "owner_accepted" as const } : {}),
    attempts: status.attempts, limit: status.limit,
  };
}

/** One terse footer line, the same words the app shows; undefined while there is no goal. */
export function goalStatusLine(status: GoalStatus): string | undefined {
  const brief = goalBrief(status);
  if (!brief) return;
  const parts = [`Goal ${brief.state}`];
  if (brief.state === "met") parts.push(brief.completion === "verified" ? "verified" : brief.completion ? "owner accepted" : "");
  else if (brief.reason) parts.push(brief.reason);
  if (brief.state === "active" || brief.state === "paused") parts.push(`${brief.attempts}/${brief.limit} automatic turns`);
  return clipText(parts.filter(Boolean).join(" · "), 200);
}

export function showGoalStatus(ui: Pick<ExtensionUIContext, "setStatus">, status: GoalStatus): void {
  ui.setStatus(GOAL_STATUS_KEY, goalStatusLine(status));
}

/** The pane's `/goal`; the app reaches the same `run` through the `goal` session action. */
export function installGoalCommand(pi: Pick<ExtensionAPI, "registerCommand">, host: {
  run(command: GoalCommand): GoalCommandResult | Promise<GoalCommandResult>;
  notice(text: string, tone: "text" | "error", ui: ExtensionUIContext): void;
  /** Owner pane ingress only; anything else is refused before `run`. */
  allowed?: () => boolean;
}): void {
  pi.registerCommand(GOAL_COMMAND, {
    description: GOAL_DESCRIPTION,
    getArgumentCompletions: goalCompletions,
    handler: async (args, ctx) => {
      if (host.allowed && !host.allowed()) {
        host.notice("Goal commands are accepted only from the owner's terminal or the app's goal action", "error", ctx.ui);
        return;
      }
      try {
        const result = await host.run(parseGoalCommand(args));
        host.notice(result.message, result.ok ? "text" : "error", ctx.ui);
      } catch (error) {
        host.notice(error instanceof BridgeRefusal ? error.reason : error instanceof Error ? error.message : String(error), "error", ctx.ui);
      }
    },
  });
}
