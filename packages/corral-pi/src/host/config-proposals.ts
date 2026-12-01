// Configuration proposals in the Pi terminal (T-2254): once a shell call's `config propose` or
// `config status` output reports a proposal, the pane notes its ID and state and points to the
// Corral app, where the owner reviews it. This host never reviews or decides a proposal: the
// daemon accepts those only from an authenticated app device, and this process also runs the agent.
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";

const STATES = ["pending", "saved", "rejected", "stale", "expired"] as const;
type State = (typeof STATES)[number];
const ID = /^[0-9a-f]{32}$/;

const isState = (state: unknown): state is State => STATES.includes(state as State);

/** The proposals a proposal command's JSON (`{"id","state"}`) or human (`<id>: <state>`) output reports. */
export function reportedProposals(command: string, output: string): { id: string; state: State }[] {
  // Global flags (`--json`, `--root <dir>`) may come before `config`.
  const call = /(?:^|[\s;&|(/"])(?:corral|corral-next|\$CORRAL"?)(?:\s+(?:--root\s+[^\s-]\S*|-\S+))*\s+config\s+(?:propose|status)\b/;
  if (!call.test(command)) return [];
  try {
    const parsed: unknown = JSON.parse(output.trim());
    if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
      const { id, state } = parsed as Record<string, unknown>;
      return typeof id === "string" && ID.test(id) && isState(state) ? [{ id, state }] : [];
    }
  } catch { /* human output */ }
  return output.split("\n").flatMap(line => {
    const match = /^([0-9a-f]{32}): ([a-z]+)\b/.exec(line.trim());
    return match && isState(match[2]) ? [{ id: match[1] as string, state: match[2] }] : [];
  });
}

/** The pane's note for one reported proposal; it carries no configuration content. */
export function proposalNote(id: string, state: State): string {
  const where = "Review it in the Corral app, in this conversation's page (Apply and Reject are there only).";
  return state === "pending"
    ? `Configuration proposal ${id} is waiting for your review. ${where}`
    : `Configuration proposal ${id}: ${state}. ${where}`;
}

export function installProposalNotices(pi: ExtensionAPI, note: (text: string) => void): void {
  pi.on("tool_result", event => {
    if (event.toolName !== "bash" || event.isError) return undefined;
    const command = (event.input as Record<string, unknown>).command;
    if (typeof command !== "string") return undefined;
    const output = event.content.flatMap(part => part.type === "text" ? [part.text] : []).join("\n");
    for (const { id, state } of reportedProposals(command, output)) note(proposalNote(id, state));
    return undefined;
  });
}
