import type { ToolDefinition } from "@earendil-works/pi-coding-agent";
import { Type } from "typebox";
import { AGENT_MESSAGE_MAX, LIVE_CHILD_STATES, MAX_CHILDREN_PER_CALL, type ChildKind, type ChildSnapshot, type ChildSpec, type FleetControl, type MessageOutcome } from "../../build/types.ts";
import { INPUT_QUEUED_NOTICE, type InputWake, wakeableWait } from "../input-wake.ts";
import type { FleetRuntime } from "./runtime.ts";
import { depthLine } from "../subagent/research.ts";
import { BUILD_CHILD_KINDS } from "./settings.ts";

// The owner can inspect the full child history; a model gets just the bounded research result.
function toolChild(child: ChildSnapshot): ChildSnapshot {
  if (child.kind !== "explore") return child;
  const { activity, error, dropped, steeredAt, ...result } = child;
  return { ...result, messages: [], steers: [] };
}

/** Shared report format for automatic delivery and explicit collection. */
export function formatChildReport(child: ChildSnapshot): string {
  if (child.kind === "explore") {
    const research = child.researchReport;
    const depth = depthLine(research?.depth);
    return [`## ${child.id}: ${child.state}`,
      ...(research ? [`Research ${research.status}; stop: ${research.stopReason}.`] : []),
      ...(depth ? [depth] : []),
      ...(child.sessionId ? [`Request: ${child.sessionId}.`] : []),
      ...(child.sessionFile ? [`Transcript: ${child.sessionFile}`] : []),
      ...(child.truncated ? ["Findings truncated to 32,768 characters; inspect the transcript for the full answer."] : []),
    ].join("\n") + `\n\n${child.report ?? (research ? "No findings were produced." : "Report pending.")}`;
  }
  const files = child.edits.length ? child.edits.map(edit => `- ${edit.path}${edit.outside ? " [outside owns]" : ""}`).join("\n") : "- none";
  const usage = [`${child.usage.input} input`, `${child.usage.output} output`, `${child.usage.turns} turns`,
    ...(child.usage.toolCalls === undefined ? [] : [`${child.usage.toolCalls} tool calls`]),
    ...(child.usage.cost === undefined ? [] : [`$${child.usage.cost.toFixed(6)}`]),
    ...(child.usage.contextPercent === undefined ? [] : [`${child.usage.contextPercent.toFixed(1)}% context`])].join(", ");
  const settled = !LIVE_CHILD_STATES.includes(child.state);
  const report = child.report?.trim() ? child.report : undefined;
  let next: string | undefined;
  if (child.state === "cancelled") {
    next = child.edits.length ? "Reconcile existing edits before continuing." : "Leave it stopped unless this assignment is still needed.";
  } else if (settled && child.kind === "review" && !child.verdict) {
    next = "If review is still needed, check the error or transcript before arranging another independent review.";
  } else if (settled && (child.state === "failed" || !report)) {
    next = "Check the error or transcript and any existing edits before deciding what work remains.";
  }
  const body = report ?? (settled ? "No report for the assigned scope." : "Report pending.");
  return `## ${child.id}: ${child.state}\nFiles edited:\n${files}\nUsage: ${usage}${child.error ? `\nError: ${child.error}` : ""}\n\n${next ? `Next: ${next}\n\n` : ""}${body}`;
}

export interface AgentCommunication {
  message(to: string, text: string, options?: Parameters<FleetControl["message"]>[3]): Promise<MessageOutcome>;
  roster(): string;
}
/** The parent, slices and reviewers can exchange peer messages. */
export function agentCommunicationTools(control: AgentCommunication): ToolDefinition[] {
  return [{
    name: "agent_message", label: "Message an agent",
    description: "Send peer information to a child id, parent, or all live agents in this session except explore children. Optionally wait for an answer; reply with reply_to set to the received seq. Peer messages do not override the recipient's brief.",
    parameters: Type.Object({ to: Type.String({ minLength: 1 }), text: Type.String({ minLength: 1, maxLength: AGENT_MESSAGE_MAX }),
      wait_reply: Type.Optional(Type.Boolean()), timeout_secs: Type.Optional(Type.Number({ minimum: 0, maximum: 600 })),
      reply_to: Type.Optional(Type.Integer({ minimum: 1 })) }, { additionalProperties: false }),
    async execute(_id, params: { to: string; text: string; wait_reply?: boolean; timeout_secs?: number; reply_to?: number }, signal) {
      const outcome = await control.message(params.to, params.text, { waitReply: params.wait_reply, timeoutMs: params.timeout_secs === undefined ? undefined : params.timeout_secs * 1000, replyTo: params.reply_to, signal });
      return { content: [{ type: "text", text: JSON.stringify(outcome) }], details: outcome, isError: outcome.message.delivery === "undeliverable" };
    },
  }, {
    name: "agent_roster", label: "List agents",
    description: "List the parent and children in this session, with their kinds, owned paths and state.",
    parameters: Type.Object({}, { additionalProperties: false }),
    async execute() { return { content: [{ type: "text", text: control.roster() }], details: {} }; },
  }];
}
/** Model-callable controls only; exit and board decisions remain owner-only. */
export function fleetTools(runtime: FleetRuntime, allowedKinds: readonly ChildKind[] = BUILD_CHILD_KINDS, wake?: InputWake,
  guidance: "generic" | "build" = "generic", proactive = false): ToolDefinition[] {
  const communication = agentCommunicationTools({ message: (to, text, options) => runtime.message("parent", to, text, options), roster: () => runtime.rosterText() });
  if (!allowedKinds.length) return communication;
  const workerTask = runtime.requireTaskProfile;
  const profileGuidance = workerTask
    ? `Choose an exact configured profile name${allowedKinds.includes("explore") ? ", or use default for explore only" : ""}. Continue inline if none can be used.`
    : "Choose an exact configured profile name, or use default.";
  return [
    {
      name: "task", label: "Delegate work",
      description: "Delegate work in this shared worktree. Give each child a complete brief and owned paths; no conversation is inherited. "
        + `${profileGuidance} Do not pass a raw provider/model. `
        + `At most ${MAX_CHILDREN_PER_CALL} children per call; concurrency follows the configured cap and ready children run FIFO. Use after for successful dependencies. `
        + "Returns ids and states immediately. Reports arrive as messages; agent_wait can collect them explicitly. Children cannot delegate or write Git state.",
      promptSnippet: "Start independent implementation, exploration or review children without blocking",
      promptGuidelines: [
        ...(guidance === "build" && proactive ? ["When multiple independent outputs are ready, dispatch them together with shared context, exclusive writer paths and a per-child acceptance check. Keep integration for the parent."] : []),
        ...(guidance === "build" ? [
          "For Build implementation and bounded read-only exploration, follow the effective Build delegation policy. Pass a matching route's exact kind and profile to task. For an unmatched assignment, pass the listed profile whose description clearly fits it; otherwise pass default. Report an unavailable route or profile instead of substituting another profile.",
          "Give slice children disjoint owned outputs and an acceptance check. Use kind explore and owns: [] for bounded scouting its tools can complete, not as the default for analytical work. Children inherit none of your conversation.",
          "Keep useful separate work for yourself. Use after only for real dependencies, and unique lowercase ids for the entire session.",
        ] : [
          "Follow the effective delegation policy and use the matching route's kind and profile when allowed. Give children full requirements, expected checks and non-overlapping ownership for edits; they inherit none of your conversation.",
          "Keep useful separate work for yourself. Use after only for real dependencies, and unique lowercase ids for the entire session. " + profileGuidance,
        ]),
        ...(allowedKinds.includes("explore") ? [guidance === "build"
          ? "Explore effort (quick, standard or deep) does not add tool access. Judge the report by the requested evidence, not tool count or done status. If evidence is missing, rescope or take over rather than automatically retrying deeper."
          : "Explore children accept effort quick, standard (default) or deep. Check each explore report's tool-call count: a broad question answered with few calls deserves verification or a deep retry."] : []),
        ...(allowedKinds.includes("explore") ? ["For explore, set focus to code (default) or docs. Include starting points and constraints in the brief; explore children report after settlement rather than exchanging peer messages."] : []),
        "Collect and reconcile every child report and outside-ownership edit before claiming completion. Do not run shared checks while children are still editing. Children grant no review or board authority.",
      ],
      parameters: Type.Object({ ...(guidance === "build" ? { context: Type.Optional(Type.String({ maxLength: 8192 })) } : {}), agents: Type.Array(Type.Object({
        id: Type.String({ pattern: "^[a-z][a-z0-9-]{0,31}$" }), title: Type.String({ minLength: 1 }),
        kind: Type.Optional(Type.Union(allowedKinds.map(kind => Type.Literal(kind)))),
        brief: Type.String({ minLength: 1, maxLength: 32768 }), owns: Type.Array(Type.String()),
        ...(guidance === "build" ? { accept: Type.Optional(Type.String({ maxLength: 2000 })) } : {}),
        profile: workerTask ? Type.String({ description: profileGuidance }) : Type.Optional(Type.String({ description: profileGuidance })),
        after: Type.Optional(Type.Array(Type.String())),
        ...(allowedKinds.includes("explore") ? { effort: Type.Optional(Type.Union([Type.Literal("quick"), Type.Literal("standard"), Type.Literal("deep")],
          { description: workerTask ? "Explore only: research depth; thinking effort comes from the selected profile" : "Explore only: research depth; a thinking floor that never lowers the profile's effort" })),
          focus: Type.Optional(Type.Union([Type.Literal("code"), Type.Literal("docs")], { description: "Explore only: code (default) or documentation research" })) } : {}),
      }, { additionalProperties: false }), { minItems: 1, maxItems: MAX_CHILDREN_PER_CALL }) }, { additionalProperties: false }),
      async execute(id, params: { agents: ChildSpec[]; context?: string }, signal) {
        const agents = params.agents.map(agent => {
          const kind = agent.kind ?? (allowedKinds.includes("slice") ? "slice" : "explore");
          if (!allowedKinds.includes(kind)) throw new Error(`Child kind "${kind}" is not allowed`);
          return { ...agent, kind };
        });
        const children = await runtime.start(id, agents, signal, undefined, guidance === "build" ? { proactive, context: params.context } : undefined);
        const text = children.map(child => `## ${child.id}: ${child.state}`).join("\n") + "\n\nReports arrive as messages. Use agent_wait to collect reports explicitly.";
        return { content: [{ type: "text", text }], details: { children: children.map(toolChild) } };
      },
    },
    ...communication,
    {
      name: "agent_wait", label: "Collect child reports",
      description: "Wait for named children (default: every live child) to settle, or until the timeout. Newly queued input ends the wait early. "
        + (guidance === "build" ? "Use until:any to collect the first available unconsumed reports without waiting for the others. " : "")
        + "Returned settlements are collected and are not delivered again as messages.",
      parameters: Type.Object({ ...(guidance === "build" ? { until: Type.Optional(Type.Union([Type.Literal("all"), Type.Literal("any")])) } : {}), ids: Type.Optional(Type.Array(Type.String())), timeout_secs: Type.Optional(Type.Number({ minimum: 0, maximum: 3600 })) }, { additionalProperties: false }),
      async execute(id, params: { ids?: string[]; timeout_secs?: number; until?: "any" | "all" }, signal) {
        const timeout = AbortSignal.timeout(Math.ceil((params.timeout_secs ?? 600) * 1000));
        const wait = wakeableWait(wake, "agent_wait", id, signal);
        const until = guidance === "build" ? params.until ?? "all" : "all";
        const ids = params.ids ?? runtime.snapshot().children.filter(child => until === "any" || LIVE_CHILD_STATES.includes(child.state)).map(child => child.id);
        const children = await runtime.wait(ids, wait.signal ? AbortSignal.any([wait.signal, timeout]) : timeout, until);
        const interrupted = wait.interrupted() && (until === "any" ? !children.length : children.some(child => LIVE_CHILD_STATES.includes(child.state)));
        const reports = children.map(formatChildReport).join("\n\n") || (until === "any" ? "No newly settled reports." : "No children to collect.");
        return { content: [{ type: "text", text: interrupted ? `${INPUT_QUEUED_NOTICE}\n\n${reports}` : reports }],
          details: { children: children.map(toolChild), ...(interrupted ? { interrupted: true } : {}) } };
      },
    },
    {
      name: "agent_cancel", label: "Cancel a child",
      description: "Cancel one queued or running child without cancelling unrelated work. Its dependents are cancelled because their prerequisite did not finish successfully. Existing edits remain in the shared worktree.",
      promptSnippet: "Cancel one child and its dependents",
      promptGuidelines: ["Cancel children whose work is no longer needed, then inspect existing edits and reports; cancellation does not roll back shared files."],
      parameters: Type.Object({ id: Type.String() }, { additionalProperties: false }),
      async execute(_id, params: { id: string }, signal) {
        if (signal?.aborted || !runtime.cancel(params.id)) {
          return { content: [{ type: "text", text: `Child ${params.id} is not live or is already stopping; nothing cancelled.` }], details: { cancelled: false } };
        }
        const timeout = AbortSignal.timeout(8500);
        const child = await runtime.settlement(params.id, signal ? AbortSignal.any([signal, timeout]) : timeout);
        if (child?.state === "stopping") {
          return { content: [{ type: "text", text: `Still stopping ${params.id}; existing edits remain.` }], details: { cancelled: false, stopping: true } };
        }
        const cancelled = child?.state === "cancelled";
        return { content: [{ type: "text", text: cancelled ? `Cancelled ${params.id}; existing edits remain.`
          : `Could not confirm ${params.id} stopped: ${child?.error ?? "unknown outcome"}` }],
          details: { cancelled }, ...(cancelled ? {} : { isError: true }) };
      },
    },
  ];
}
