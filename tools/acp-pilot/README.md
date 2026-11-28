# External harness pilot

Two independent workflows: run an agent as an ACP subprocess, or [use Corral from a session you started yourself](../../docs/guide/native-agent-skill.md). Neither requires an MCP server. The ACP client here is a developer probe, **not** an app session backend. For a task you want to run in a native TUI today, see the pane profiles below.

## Exercise one ACP turn

On a POSIX host with Python 3, use an installed, already authenticated agent. From this checkout, run in a fresh directory rather than exposing a working project:

```sh
scratch=$(mktemp -d)
python3 tools/acp-pilot/client.py --cwd "$scratch" \
  --prompt 'Reply with exactly ACP-PILOT-OK. Do not use tools.' -- agy acp --sandbox
# Alternatively, change the command after -- to: opencode acp
```

Expected: `protocolVersion: 1`, `newSession: true`, `stopReason: end_turn`, and the marker in `text`. Exit zero means a valid exchange, **not** that the model complied or that a board task is complete. Omit `--prompt` to probe session creation without requesting inference. Run `--help` for time limits and output controls. Each run starts a fresh session. Remove the scratch directory after use; the agent may separately retain session history in its own store.

No Corral MCP servers, client filesystem tools or client terminals are provided. The probe denies permission requests rather than granting or forwarding them. That does **not** sandbox a harness's own tools: use harmless prompts and trust the installed binary and its configuration. Keep the harness's native permission controls on. The probe doesn't implement an approval UI, journal, reconnect, resume, task submission, or metering.

## Existing terminal option (no ACP)

For a workspace using the `herdr` runner, merge the desired tables from [pane-profiles.toml](pane-profiles.toml) into `.corral-next/corral.toml`, then run `corral-next config check`. Do not replace an existing workspace config. Choose `agy-pane` or `opencode-pane` when dispatching a real worker. `{prompt_ref}` gives the TUI an instruction to read the task's generated prompt. These are ordinary terminal sessions, not Pi hosts or structured ACP sessions. No profiles are installed automatically.

## Live evidence — 2026-11-28

| Installed harness | ACP v1 prompt in disposable directory | Skill + CLI on disposable board |
|---|---|---|
| Antigravity `agy` 1.5.19 | `agy acp --sandbox` returned exactly `ACP-PILOT-OK`, `end_turn`, zero permission requests | `agy --sandbox -p '/corral …'` returned a fresh task title that was not in the prompt. In a separate run it attached the specified synthetic report to `T-001`; the retrieved `T-001:1` matched the source bytes. |
| OpenCode 2.3.2 | `opencode acp` returned the same marker, `end_turn`, zero permission requests | Not exercised. |
| Codex CLI 0.172.0 | No `codex-acp` binary on PATH; no adapter installed for this check. | `codex exec --ephemeral` with the checkout-local skill returned a fresh task title that was not in the prompt. |

In a second ACP run with each harness, `--cancel-on-update --no-text` sent `session/cancel` on the first update. **Both agents** returned `cancelSent: true` and `stopReason: cancelled` before the deadline. This checks turn interruption, not crash recovery or worktree release. Neither cancellation run triggered a permission request.

### Board-backed coding task

Reproduce with `bash tools/acp-pilot/live-task.sh agy` or `bash tools/acp-pilot/live-task.sh opencode`. This opt-in test requires `corral-next` on PATH and may consume inference quota. It creates a disposable board and Python project, puts the requested behavior in the task body rather than the model prompt, installs the skill in the project, and checks the on-disk implementation before and after the ACP turn. It does not dispatch a Pi worker or touch the live board. This is an outcome test, not a trace of which tools the agent used.

- **Antigravity: failed the coding task.** The client denied one live permission request; `agy` returned `end_turn`, but the first assertion still failed. The probe does not inspect the permission payload, so this does not identify which action needed approval. Supporting this workflow requires an owner-facing approval path rather than treating `end_turn` as task success.
- **OpenCode: passed the coding task.** Its turn returned `end_turn`, requested no ACP permissions, and the previously failing function passed all three assertions. An agent not requesting permission is not evidence that its tools are sandboxed.

The pane config fragment passed `corral-next config check` in a fresh workspace; interactive pane dispatch was not exercised. No tests ran against the owner's board.
