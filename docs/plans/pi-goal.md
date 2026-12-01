# A persistent `/goal` for corral-pi

Status: design proposal, not a shipped command. Start with owner-driven Build and assistant chat. No board worker, PM, reviewer, automation session, daemon timer, or background relaunch in v1.

**Recommendation:** remember the owner's finish line in the session transcript. While the session is running, let the Pi host start one more turn when the last one settles and the goal still needs work. Persist the objective, not an instruction to keep spending after a crash. `/goal` says **what must become true**; `/todo` says **what to do next**. Neither grants permission or proves success.

## What existing harnesses do

| Precedent | Observed behavior | What to borrow or change |
|---|---|---|
| [OpenAI Codex goals](https://developers.openai.com/cookbook/examples/codex/using_goals_in_codex) · [actual continuation prompt](https://github.com/openai/codex/blob/main/codex-rs/ext/goal/templates/goals/continuation.md) | Reintroduces the thread objective and token budget. Asks the agent to check the current state against *every* requirement, not narrow the objective to the subset it finished. | Keep the owner’s wording intact. Give the next turn the missing evidence, not a long replay of its own summaries. |
| [Claude Code `/goal`](https://code.claude.com/docs/en/goal) | A separate small model reads the condition and conversation after a turn and judges **met / not yet met / impossible**. It does not inspect files or run checks itself. `/loop` is different: it repeats on a schedule. | Show the reason for continuing or stopping. Don’t pay a second model to interpret every turn when Corral already holds the decisive gate or review result. Preserve blocked goals rather than treating “impossible” as final. |
| [Community `pi-goal` extension](https://github.com/code-yeongyu/pi-goal#readme) | Stores a goal by Pi session ID, shows a footer, and queues hidden continuation prompts on startup and after active turns. The agent can create a goal or mark it complete. | Borrow the small command surface and visible status. Don’t let a model install its own persistent directive or let a startup hook race an owner message. |

These are source/documentation comparisons, not runtime benchmarks. The meaningful difference for Corral is **who decides to run again, and on what evidence**.

## What the owner experiences

```text
/goal Fix the export regression; the targeted regression must pass and the candidate must be ready for my Land decision.
Goal active · 0/8 automatic turns
…
Goal met · regression passed · gate and review apply to the offered head
Build is waiting for you: Keep / Iterate / Land
```

- `/goal <objective>` starts work immediately when idle. Accept goal commands only through explicit owner ingress (pane or typed app action), not from tools, children, automation, or quoted chat text. This preserves Corral's existing local trust model; the owner socket does not authenticate against arbitrary code running as the same OS user. Refuse a new set while busy. Replacing an existing goal creates a new identity and invalidates old results; `/goal set <text>` escapes reserved command words.
- `/goal` costs no model call: show the verbatim objective, status, last change or blocker, evidence, and turns used. Surface the same short status in the pane and the app. Use a typed session action for the app, not a chat message masquerading as a command.
- `/goal pause` stops future automatic starts immediately; it does not kill a tool mid-write. Esc/Stop interrupts the current run **and** pauses continuation. `/goal resume` starts the next turn on an eligible idle host or reports why it cannot. Resuming the session itself never re-arms a paused goal. `/goal clear` removes it from future turns; history remains on that branch.
- `/goal accept` is the owner's verdict on a presented completion claim. It never substitutes for a gate, approves a plan, or lands a build. Ordinary owner messages take priority but do not silently replace the objective or replenish its allowance.

## The loop and its stopping rule

1. **Start with the original objective.** Supply a short model-visible note with goal ID/revision, exact objective, last material result, outstanding condition, and remaining turns. Restore that note after compaction, including compaction during a run. Keep it out of the system prompt. Its provenance is an owner goal plus host bookkeeping, not a new user message.
2. **Do work and report a result.** A narrow agent tool can report `progress`, `blocked`, or `claim_met` for the current revision. A report names the affected condition and references an observable result (e.g. turn/tool result, artifact, or candidate-bound gate). The tool cannot set, rewrite, resume, or accept goals. A claim is provisional until the turn settles successfully.
3. **Evaluate evidence separately from starting turns.** Check evidence at settlement, and check it again without a model call when a validated Finish offer is published (including an owner opening Finish while idle). `build_finish` can defer publication until after settlement. A pending offer stops new work but does not prove readiness. Use Build’s existing readiness decision for that live offer, including candidate, base, policy, gate configuration and review identity; do not approximate it with matching commits. For the example above, the named regression must also have a trusted receipt bound to those inputs (e.g. it is the configured gate command). A generic shell result can support owner judgment, not verified candidate status. On offer invalidation or owner choice, refresh the displayed readiness without rearming or making an admission decision. V1 should support a small set of such checks, **not** arbitrary natural-language-to-shell predicates. If even one criterion is subjective or not representable, show the claim and its evidence as **needs owner judgment**; do not certify the prose or loop asking for another opinion. For example, “make exports easier to understand” needs the owner's judgment even when tests pass. Do not auto-certify model-selected criteria unless the owner explicitly selected/confirmed their mapping to the full goal; otherwise use owner judgment.
4. **Start at most one follow-up.** On a successful `agent_settled` with unmet conditions and actionable work, admit one tagged goal turn immediately or not at all. Never periodically poll. Owner input, answers, real job/child completions, and existing Build/plan decisions win. If actionable work remains after one of those inputs, reevaluate at its settlement. An owner-only wait or unresolved permission request blocks further goal starts; if no supported event can wake a wait, say so and require `/goal resume`.
5. **Bound the run, not the objective.** Proposed initial defaults: eight automatic starts per explicit arm, and pause after two consecutive turns with no new relevant evidence. Count started turns, not callbacks or tool calls. A repeated result, paraphrased blocker, or Todo revision alone is not progress. Unknown progress counts toward the no-progress stop; the hard turn limit still holds if the model keeps finding spurious evidence. These are turn bounds, not dollar caps. Honor existing provider and tool limits; on a failed or cancelled turn do not retry via `/goal`. Show the reason and the remaining work. Only explicit resume after a pause starts another allowance; show lifetime usage separately.

At any point the state is **active**, **waiting** (named dependency or owner verdict), **paused** (reason and explicit resume required), **met** (verified or owner-accepted, labeled distinctly), or **absent**. Only active can start work. A verified completion can be recorded even when a Finish offer is open; *starting another turn* must never supersede that offer. If the goal literally requires landing, wait for the owner rather than claiming that readiness is landing.

## Where it fits in this repository

- **One authority:** a small host module projects versioned `corral_goal` custom entries from the active transcript branch, following [`PlanMode`](../../packages/corral-pi/src/host/plan-mode.ts). Record goal ID, revision, arm ID, owner action, state/reason and bounded evidence references. Tag the *admitted input* with goal ID, arm and causal turn; a line of text saying it is a continuation is not proof. A new chat starts empty. A resumed or rewound active branch displays the recovered objective and evidence but requires explicit resume; never replay a possibly applied mutation. Ignore evidence from discarded branches or previous revisions. No project file or second writable copy of goal state.
- **One admission point:** use the `agent_settled` and queue preflight/start checks in [`HostSession`](../../packages/corral-pi/src/host/session.ts) and input facts in [`HostQueue`](../../packages/corral-pi/src/host/queue.ts). For initial, resume and automatic starts, respect RemoteOwner's durable session pause (including a pending idle pause) and its held and deferred owner input before Pi's queue. Reserve `(goal ID, arm, causal turn)` once and recheck revision, branch, live host, owner ingress, queues, waits, plan mode, compaction, cancellation, and *pending as well as visible* Finish offers immediately before start. If any loses the race, discard the reminder; don't park it in a durable follow-up queue. An already recorded start consumes the attempt. On uncertain recovery pause and reconcile, don't resend. Setting a goal never grants trusted automation status, broader tools, or another role’s authority.
- **Todo is input, not the motor:** [`request-execution.md`](../../packages/corral-pi/assets/request-execution.md) describes bounded Todo reminders. In this checkout [`LocalControlPlane.todoSnapshot`](../../packages/corral-pi/src/host/local.ts) returns `continued: null`, and [`todo-ledger.ts`](../../packages/corral-pi/src/build/todo-ledger.ts) records wait checks, not event subscriptions. Do not depend on a local Todo scheduler or start one as part of this feature. If another source delivers a valid reminder, coalesce at host admission. Finishing a plan may still leave the goal unmet.
- **Two views, one command:** follow [`remote/commands.ts`](../../packages/corral-pi/src/host/remote/commands.ts) for capabilities and typed actions. Display automatic turns as Corral activity with a short reason, not as owner speech. Plan mode keeps all its existing restrictions: defer goal execution until the owner exits planning and explicitly resumes. Worker submission reminders and Build exit orchestration remain separate.

**Alternatives rejected for v1:** a standalone stop hook is smaller but cannot be the final arbiter of owner/Finish races; a `goal.json` sidecar survives restart but can disagree with a rewound transcript; a daemon scheduler adds host relaunch and unattended spending semantics the owner didn't ask for. A fresh verifier model may be useful later for advice on ambiguous claims, but its opinion is not an authoritative gate or owner acceptance.

## Acceptance checks for implementation

| Scenario | Required observation |
|---|---|
| An unfinished goal spans three settled runs and compaction | Each run sees the original wording and the missing condition; no duplicate start, no new Todo required. |
| Owner input, pause, replacement, or a Finish offer arrives between decision and start | The stale start is refused. Owner input/offer remains intact; no stale turn is delivered later. |
| A question or approval is outstanding; a turn fails; a tool's side effect is uncertain on restart | No repeat call. Status names the wait/pause and how to proceed. Reopening the UI costs no model call. |
| Rewind to before set, or rewind across a completion | Respectively no goal, or recovered unmet goal disarmed; no later-branch proof survives. |
| Todo is done, but a required result is missing, on a stale head, or subjective | No verified completion. Continue for obtainable evidence; show unverifiable claims to the owner once. |
| Identical progress twice, or eight automatic starts despite changing reports | Pause with reason and count, keep the objective, and require explicit resume. |
| Validated Finish offer is published after settlement or from idle | Matching receipts update goal status with no model call; the offer is neither withdrawn nor answered. |
| Finish-ready Build vs. “land my build” | Identical candidate evidence can satisfy the first goal but never authorize or imply the second. |

Implement in order: branch state and owner controls; single-turn admission and bounds; evidence-backed completion and matching pane/app status. Leave unattended cross-session goals, arbitrary verifier scripts, and a second-model judge out of this first version.
