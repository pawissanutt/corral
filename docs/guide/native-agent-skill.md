# Use Corral from Antigravity CLI or OpenCode

The opt-in [Corral skill](../../skills/external/corral/SKILL.md) lets your own agent inspect a local Corral board and, with your approval, publish a file as an artifact. The session stays in your harness: installing the skill does not register it in Corral, bind it to a task run, or give it a submit, review, or land workflow. It needs no MCP server and does not require an [ACP profile](external-harnesses.md). For a Corral-launched task-bound session, use its assigned tools instead.

## Install in one checkout

You need `corral-next` on the harness shell's `PATH` and an existing Corral workspace. The Corral workspace root (containing `.corral-next`) can be separate from the checkout where you start the agent.

The skill ships in the Corral source tree at `skills/external/corral/SKILL.md`. If you used the binary installer, get the source checkout or source archive for your Corral version and copy it yourself; the installer does not put it in your workspaces. For both [Antigravity CLI (`agy`)](https://antigravity.google/docs/customization-discovery?tab=cli) and [OpenCode](https://opencode.ai/docs/skills/), use `.agents/skills/corral/SKILL.md` in the project where you intend to use it:

```sh
source_checkout=/absolute/path/to/corral-source
agent_checkout=/absolute/path/to/agent-project
skill_dir="$agent_checkout/.agents/skills/corral"
mkdir -p "$skill_dir"
cp -i "$source_checkout/skills/external/corral/SKILL.md" "$skill_dir/SKILL.md"
```

For OpenCode-only discovery, use `.opencode/skills/corral/SKILL.md` instead. Install only one copy and start a fresh harness session in the checkout. Leave the copy untracked if this is a personal opt-in, not a project-wide choice. To opt out, remove the copied file and restart the session.

## Try it

From the shell, point at your **Corral workspace**, not necessarily the agent checkout:

```sh
workspace=/absolute/path/to/initialized/corral-workspace
corral-next --root "$workspace" --json list
corral-next --root "$workspace" --json show T-12
corral-next --root "$workspace" --json artifact list T-12
```

Substitute a real task ID from your board. In the harness, ask: “Use the Corral skill to inspect task `T-12` in `/absolute/path/to/initialized/corral-workspace`. Summarize its status and latest recorded checks. Don't modify the board.” In `agy`, `/skills` lists discovered skills.

You can use the same commands directly without an agent. For an approved publication, confirm the workspace, exact task ID (or configured project name), and absolute path to the reviewed file. Check that the file contains no credentials or unrelated private data:

```sh
corral-next --root "$workspace" artifact add T-12 /absolute/path/to/report.md --kind report --title 'Investigation report'
```

Unlike inspection, this writes to the board and stores a copy of the file. The command prints the artifact reference, such as `T-12:3`. An ordinary external invocation can be attributed to the local owner; it is not a contribution attributed to a dispatched worker run. The skill is guidance, not a permissions boundary: keep your harness's command approvals enabled and do not share a workspace with an agent you would not trust to use your local CLI access.
