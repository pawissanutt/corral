# Use an external harness with Corral (ACP)

Corral can launch an Agent Client Protocol (ACP v1) harness such as Antigravity CLI (`agy`) or OpenCode for **Build**, **Code**, and **task workers**. This is opt-in on a Linux or macOS workspace host. It does not change the Ask assistant or existing Pi defaults. Legacy pane profiles still use their original terminal path; Corral does not fall back to a pane or to Pi when an ACP launch fails.

For a provider-by-provider workflow comparison and acceptance checklist, see [ACP workflow parity](acp-parity.md).

Already running an agent in its own UI? Use the separate [opt-in Corral skill and CLI workflow](native-agent-skill.md) to inspect a board or publish an approved artifact. Corral does not adopt that conversation or bind it to a run by matching the checkout. ACP does not install the skill or serve MCP.

## Opt in and check a profile

1. Upgrade the Corral client, daemon and installed `corral-pi` host together, then reconnect. The daemon must advertise `session.acp.v1`; if ACP is unavailable, fix the installed host or upgrade before creating ACP sessions. The app talks to the daemon, so an executable on a paired device's `PATH` does not count.
2. Install the harness yourself on the daemon machine and set up its provider access under the account and environment that will run it. Corral does not install adapters, start a sign-in flow, or store provider credentials for ACP. Do not put credentials in argv or profile fields.
3. In **Settings → Configuration → Harnesses → ACP presets**, choose **Add** on the **agy** or **OpenCode** preset. **agy-auto** is a separate preset that requests the agent's Auto policy; leave it out unless you want that policy. Presets edit the draft only and don't route tasks to it or start anything. For a custom harness, configure its executable and arguments separately, then point a profile at it in **Profiles**. **Save** and reopen the profile under **Profiles** to check the saved values.
4. Select **Probe saved profile**. Harnesses shows daemon executable detection and a separate ACP host status; neither is a protocol or auth test. The explicit probe opens a temporary session without a prompt; it can show the agent's option names, IDs, current values, last probe time, or a refusal. It does not prove authentication or a successful turn. **Not probed** is normal before probing those settings or after a daemon restart. After a successful probe, the profile's **Default mode ID**, **Model** and **Effort** let you pick from the IDs the agent reported, or choose **Type an ID…** for any other. A real launch negotiates again. For a rejected launch, check the executable in the daemon's environment, provider access and the requested IDs; don't switch to Auto to work around a refusal.

For file-based setup, merge the desired tables from [the example profiles](../../tools/acp-pilot/acp-profiles.toml) into `.corral-next/corral.toml` rather than replacing the file or an existing pane harness. The basic `agy` example is:

```toml
[harnesses.agy]
kind = "acp"
acp_argv = ["agy", "acp", "--sandbox"]

[profiles.agy]
harness = "agy"
```

A harness has a `kind`: `"pi"`, `"acp"` or `"command"`. If omitted, it is `"acp"`
when `acp_argv` is present, otherwise `"pi"` when the harness is named `pi`, and
`"command"` otherwise. An explicit `"acp"` kind requires `acp_argv`, and a harness
with `acp_argv` must use `"acp"`. A profile with `acp_mode` uses ACP regardless of
its harness kind.

| Job | pi | acp | command |
|---|---|---|---|
| Task worker | yes | yes | yes |
| Task reviewer | yes | no | yes |
| Chat and Ask | yes | no | no |
| Automation agent | yes | no | no |
| Build or Code session | yes | yes | no |
| Child | yes | no | no |

For a Pi-kind harness other than `pi`, workers and reviewers use its command template.
Chat, automation, Build, Code and children start `corral-pi` directly, using only the
harness's `model_flag` and `effort_flag`.

A harness uses exactly one of `acp_argv` or a legacy `command`. The argv list is literal: the first entry is the executable, remaining entries are individual arguments. No shell expansion or runner templates; don't use `model_flag`, `effort_flag`, profile `args` or Pi `fallback` to configure it. ACP workers do not use the legacy `[runner].wrap` or project command wrapper. `acp_mode`, `model` and `effort` in `[profiles.<name>]` are the agent's opaque option IDs, not Corral permission presets or Pi model selectors.

## Start Build or Code

Open **Agents → New → New build session…** or **New code session…**. Choose the project and switch **Agent** from **corral-pi** to a saved ACP profile (shown as *harness · profile*, e.g. **agy · agy-auto**). This is a workspace `[profiles]` entry, not a Pi `[build.profiles]` child profile. Start with a **New worktree** for Build. Code uses the selected project's existing checkout; so does **In the checkout** for Build. Read the checkout warning and use a disposable or dedicated checkout for an initial trial. A checkout ownership check does not sandbox the agent or prevent unrelated programs from writing to the checkout.

The launch sheet offers Mode, Model and Effort overrides based on a matching probe. A launch override wins over the profile; an unset profile value leaves the agent default unchanged (no setter, not a value named `default`). Override choices from an earlier probe aren't proof of the next session's settings. An unsupported or rejected request fails before the first prompt instead of silently choosing a different setting. The session header distinguishes chosen mode from reported effective mode. In **Details → ACP settings**, an enrolled owner can change advertised settings when the session is idle with no pending work; stale or busy requests don't change the setting. This changes the session, not the saved profile. A native `plan` mode is neither Corral Plan approval mode nor verified read-only access.

## Dispatch a task worker

On a **Ready** or **Backlog** task, use **Dispatch…** and choose the ACP worker **Profile**. Leave **ACP mode** blank to inherit the profile or agent policy; otherwise enter the exact advertised mode ID. The CLI is equivalent:

```sh
corral-next --root /absolute/path/to/workspace dispatch T-12 --profile agy
# Only by explicit choice, if this agent advertises the ID:
corral-next --root /absolute/path/to/workspace dispatch T-12 --profile agy --acp-mode auto
```

Use the actual task ID and run only one of these commands. A non-ACP profile rejects `--acp-mode`. If no profile is selected, normal task routing applies: task profile, first matching routing rule, project profile, then workspace default. Keep these defaults on your existing harness for a per-task rollout. Dispatch still uses task admission and a dedicated task worktree. Corral commits the run before starting the provider and sending the generated task instructions. Oversize input is refused, not sent with missing criteria.

Open the worker's run from the task to see its ACP session and reply or cancel. Task workers are trusted local programs with the existing task/run CLI binding; ad hoc Build and Code sessions have no such binding. Inspect the diff, artifacts, and checks in Corral. A turn ending, an exit code or an agent saying “done” is not a submission or verdict. The bound worker can use its assigned `done` CLI, or the owner can use **Mark done…**. Commit the intended candidate and leave the checkout clean before submitting. Corral records the candidate SHA and gates a separate snapshot of it rather than running checks in the possibly live checkout. A passing gate does not clear the writer fence. Retry and landing (including **Approve and land…**) are refused while release is unconfirmed; there is no auto-land for an ACP worker.

**Reviewers and automation are not available for ACP in this rollout.** Reviewer launch requires verified read-only candidate isolation, isolated credentials, and structured verdicts tied to the reviewed SHA and round. Automation requires isolated role policy, budget enforcement and verified activation, retirement and delivery handling. Corral refuses these profiles for those roles; Auto or `--sandbox` does not lift either restriction. Existing Pi or legacy review and Pi automation paths remain available for eligible runs; even a non-ACP reviewer cannot reuse a fenced ACP checkout.

## Approve only what you can see

- **Harness default** does not mean “always ask.” **Auto** is an agent mode, not a Corral permission bypass or a guarantee about which actions need approval. The agent may edit or run commands without contacting Corral. No client filesystem or terminal tools are exposed over ACP, but the agent can still use its own tools. Corral's permission cards and checkout fences are not OS isolation, credential isolation or spend controls.
- agy 1.5.19 does not report a working directory for its native terminal request. Corral displays **unknown**, not the session directory. With this request shape, only the exact `/bin/cat /absolute/literal/path` read can offer **Allow once**: one plain path, no extra arguments, traversal or shell expansion. Every other execute request missing its directory is deny-only.
- Build/Code and owner-dispatched workers are attended. When the agent asks, the **ACP permission request** card in the session/Questions shows the action and any command, directory or paths the agent supplied. If essential details are missing, ambiguous or cannot be safely displayed, Corral won't allow a grant. Choose **Deny** if you don't know what will run. **Allow once**, when offered, applies only to that held request. There are no standing grants, and chat, task text or tool output cannot grant permission.
- Only an enrolled owner can answer. Across devices the first valid answer wins; a stale or duplicate answer doesn't run the action again. An unattended worker's request is denied without waiting, even if an app is open. Attended requests expire after two minutes without an answer, or close earlier on cancel, turn end, stop or loss. Read the receipt rather than inferring an action ran from a button press.

## Stop, recover and opt out

The session streams the agent's text, thinking and tool details (title, files, input, output and diffs), accepts one prompt at a time, and can queue or withdraw follow-ups where offered. Build and Code can send up to four PNG, JPEG, GIF or WebP images (6 MiB in total) with a prompt, but only when the agent advertises image prompts and no turn is open. Follow-ups and task workers accept text only. Mid-turn steer, rewind, pause, Pi Finish and Plan flows, Pi delegation and compaction aren't available for ACP. Treat unreported usage and costs as unknown, not zero. The private session transcript records the agent's thoughts and tool inputs and outputs, each size-capped.

Reopening the app or restarting the daemon can reconnect to the same living host. If the host is lost, read the retained transcript and receipts. **Delivery unknown** means an input may have run; it is not retried automatically. A tasked worker with unconfirmed initial delivery stays on the existing run and can be blocked. Inspect the recorded run and its effects before deciding what to do next; don't resend, redispatch or force a second writer to resolve uncertainty.

**Cancel turn** requests interruption; it isn't **Stop session**, undo, or proof that the turn has ended. **Stop session** asks the host to stop its owned subprocess group. Neither Stop session nor a missing socket proves that a vendor service or detached writer stopped. Once exposed to ACP, the checkout can remain fenced even after a clean-looking stop. ACP host resume and automatic takeover are not available in this rollout, even if an agent advertises session loading. Corral refuses to remove an ACP Build checkout while it cannot verify writer release. If Corral reports a possible writer, leave the checkout, branch, record and fence intact and have the workspace owner recover it explicitly. Do not clear lock/marker files or force prune. Preserve work and inspect the host and any vendor processes before considering reuse. If you need another conversation, use a separately identified fresh session in a different eligible checkout, not a continuation of the old one.

To roll back **new launches only**, choose **corral-pi** under **Agent** for new Build/Code sessions and restore non-ACP worker selections in task profiles, routing rules, project defaults and the workspace default. Remove the unused ACP profile and harness after updating references if you no longer want them offered. This doesn't stop an existing host or release its checkout. Stop or recover live ACP hosts on the current Corral version and retain their records and transcripts. **Do not downgrade the store to a reader that doesn't understand ACP session records.** Back up the workspace before upgrades.

## Verify separately from the pilot

For provider-free checks on Linux, use the [interactive](../../tools/acp-pilot/interactive-smoke.py) and [worker](../../tools/acp-pilot/worker-smoke.py) scripted-peer fixtures. Pass absolute paths to candidate `corral-next`, `corrald-next` and `corral-pi`; to check the installed path, use the installed candidate executables rather than a source launcher. The fixtures use disposable state, not your board. See `--help` on each for invocation. They don't prove real provider auth, permissions or parity. The [historical Python pilot](../../tools/acp-pilot/README.md) remains a separate provider diagnostic; a successful pilot turn isn't a Corral session or worker acceptance result.
