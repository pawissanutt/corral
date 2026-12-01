# Automating board work

Use workspace rules to start an automation agent on a task block or a UTC schedule.

## Triggers and UTC timing

In **Settings → Automations**, create an agent with a Pi profile and instructions, then add a rule that names it. Choose **Task blocked** to react to a new block, or **Cron (UTC)** to run on a calendar schedule. For a fixed interval use **Settings → Advanced → File** to set the trigger; Automations shows the interval and the next scheduled UTC slot for a saved, enabled rule. Enable the rule and save the draft. Rules are workspace-wide and off by default. Preview edits a sample file; it never starts an agent.

## Ask for a dependency scout

In a Corral conversation, ask the assistant to propose one named Pi agent and one enabled rule that runs it every 48 hours. Give it an existing Pi profile, a first anchor in UTC, and the project IDs. For example, in a workspace with `corral`, `mitigraph`, and `corral-ext-mitigraph` (CXM), specify this policy:

> Check upstream releases and dependency advisories for the dependencies actually used by Corral (corral), Mitigraph (mitigraph), and CXM (corral-ext-mitigraph). Compare upstream versions with each checkout’s manifests and lockfiles; record the installed and available versions, why the update matters, and source URLs. For each worthwhile update, search the corresponding project’s existing tasks, including Backlog, for the same dependency and target version. Create a Backlog task in that project only if no existing task covers it; cite any task already tracking it instead of filing a duplicate. Do not perform upgrades, dispatch work, deploy, or send external notifications. Send one Corral Inbox handoff under corral summarizing findings, each project checked, and relevant task IDs (or that nothing actionable was found).

The assistant uses `corral-next config describe` to discover supported edits and `corral-next config propose --file <scratch.json>` to submit the agent and rule together. The assistant reports the pending proposal ID and ends the turn without waiting or polling. You can review it later. In that conversation in the Corral app, open **Review** above the composer. Check the full instructions, enabled state, anchor, and next UTC slot before pressing **Apply** once. The slot in a pending review assumes activation in the current UTC minute; the saved review uses the actual activation boundary. After saving, **Settings → Automations → Schedule** shows upcoming slots. Rules are workspace-wide: naming projects in the instructions tells the scout what to check, but does not restrict its permissions or isolate those projects.

A scalar uses the same path: for example, ask to set `limits.running` to `5`, then review and apply in the same sheet. No manual TOML edit or new assistant tool is needed for a supported proposal. If the conversation or connection is interrupted, reopen the conversation or use `corral-next config status <id>` to recover the outcome. If submission itself was interrupted, retry the unchanged scratch file with the same submission token while it is retained. A `saved` receipt and revision confirm publication, not delivery or today's configuration. Pending proposals expire after an hour; a stale or expired proposal needs a fresh preview and decision, not a forced save. See [Workspace config change sets](config-change-sets.md) for supported edits and recovery limits.

## Seeing the schedule

Automations opens with **Schedule**: one week of the saved, enabled time rules' upcoming slots, in your device's local time or in UTC. Use **Previous week**, **Today** and **Next week** to move. **Week** shows a column per day; **Agenda** lists the same slots by day and is the default on a narrow screen. A rule that fires more than four times in a day shows as one entry with its count. Select a slot to see its rule, agent, instructions, recurrence, next slots and the last outcome the daemon observed, with its chat. The details open under the slot in **Agenda** and under the week in **Week**. Task blocked, paused and unschedulable rules are listed under **Not on the clock**.

While you edit a rule's cron (or its interval in **File**), its card lists the next three slots of the unsaved draft, labelled as a draft. Discarding the draft or leaving it unsaved never changes the Schedule, starts an agent or changes past results. A trigger that cannot be scheduled gets the reason instead of dates. The slots come from the same code the daemon fires by, but they are predictions: the daemon does not catch up a missed minute, and an interval's first slot after Save is the first one after the save.

ACP task workers are not automation agents. An ACP profile can negotiate a session and still lack the isolated role policy, verified activation receipts, retirement, or budget controls a rule needs. Corral refuses that profile rather than starting a worker or a Pi chat in its place. Selecting an agent's native `auto` mode does not change this restriction.

For example, use one agent to triage blockers as they happen and review the board each weekday. The two rules use separate named chats and do not consume coding slots. Their saved entries in the merged config set look like this:

```toml
[automation.agents.triage]
profile = "pi"
instructions = "For a blocked task, read its history and comment with the next concrete action. For a scheduled review, file missing follow-ups after checking for duplicates."

[automation.rules.on-block]
agent = "triage"
event = "blocked"
enabled = true

[automation.rules.weekday-review]
agent = "triage"
cron = "0 9 * * 1-5"
enabled = true
```

The agent uses the named profile and its config, not workspace-wide Pi settings.

**Authority.** Saving an enabled rule authorizes its agent to act on the board under the interactive assistant's usual permissions. Be specific about what it should do. The host binds the saved instructions to automated turns for that rule; a block reason is data, not a new instruction or approval. Normal refusals, owner questions and approval checks still apply.

**Timing.** Set exactly one of `event`, `cron` or `interval` per rule. Cron has five numeric fields: minute, hour, day of month, month, weekday. Use `*`, comma lists, ranges or steps; Sunday is `0` or `7`. If both day fields are restricted, either can match. The example fires at 09:00 UTC Monday through Friday. A blocked rule uses committed block events, not the current list of blocked tasks.

**Fixed intervals.** This example is disabled and does not run anything:

```toml
[automation.rules.two-day-review]
agent = "triage"
interval = { every_hours = 48, anchor = "2026-02-27T09:00:00Z" }
enabled = false
```

`every_hours` is a positive whole number (at most 4,294,967,295). `anchor` is a quoted UTC time in `YYYY-MM-DDTHH:MM:00Z` form; offsets, local times and seconds other than `00` are not supported. The anchor is the earliest possible slot. From it, 48-hour slots fall on February 27, March 1, March 3 and so on, at 09:00 UTC. They do not reset at month boundaries or shift with local daylight saving time.

On Save, creating, editing or re-enabling a rule sets an activation boundary at the board head and UTC minute recorded just before config publication. An interval's first eligible slot is strictly after that boundary (the anchor itself if still in the future), and it can run only once the save succeeds. Disabling skips slots; re-enabling does not move the anchor. For hand edits, the daemon uses the board head and minute when it observes the file; it cannot detect a pause and re-enable made entirely between observations. Cron and interval rules are eligible only during their scheduled UTC minute: if the daemon misses the minute, including during downtime, it does not catch up. Interval slots the daemon has observed as disabled or elapsed are not replayed if the clock moves backward.

## Delivery

Open the rule's chat from its last result in Settings. `sent` means the host accepted the input, not that the agent completed the work. Busy, paused or waiting chats skip inputs instead of queuing them. That slot is spent; the next scheduled slot keeps its original time. Each rule can try once per UTC minute, including across restarts; additional matches are skipped. A next-run time is a scheduled slot, not a guarantee of delivery. If a submission was interrupted and the daemon cannot tell whether it arrived, it reports `delivery unknown` and does not retry. Inspect the chat and board before taking action yourself.

## Stopping

Disable the rule and save to stop future firings; this does not cancel work already underway. Terminating a chat keeps it stopped until owner intervention. End a chat to let the next firing start a replacement; if its policy changed while manually stopped, end the old chat rather than relaunching it with stale instructions. Remove or reassign a rule before deleting its agent.
