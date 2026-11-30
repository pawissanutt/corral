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

Expected: `protocolVersion: 1`, `newSession: true`, `stopReason: end_turn`, and the marker in `text`. Exit zero means a valid exchange, **not** that the model complied or that a board task is complete. Omit `--prompt` to probe session creation without requesting inference. Use `--no-text` when collecting diagnostic evidence so model output is not logged. Each run starts a fresh session. Remove the scratch directory after use; the agent may separately retain session history in its own store.

Omit `--mode` to leave native mode unchanged: no setter is sent. To test a specific advertised ID, pass `--mode ID` (for example `--mode auto` for agy if offered). The probe uses the advertised mode config selector or the advertised legacy mode setter. It requires a matching config response or, for the legacy setter, RPC success and a matching `current_mode_update` for this session before sending the prompt. An unsupported or unverified selection fails without prompting. `modeSelection` reports whether the probe left mode unchanged or which setter it verified; `mode` reports the startup mode ID (`null` if not reported, ambiguous, or not a short printable ID). An explicit mode changes only that session; do not change global preferences or enable skip-permissions.

No Corral MCP servers, client filesystem tools or client terminals are provided. The probe denies permission requests rather than granting or forwarding them. That does **not** sandbox a harness's own tools: use harmless prompts and trust the installed binary and its configuration. Keep the harness's native permission controls on. The probe doesn't implement an approval UI, journal, reconnect, resume, task submission, or metering.

## Existing terminal option (no ACP)

For a workspace using the `herdr` runner, merge the desired tables from [pane-profiles.toml](pane-profiles.toml) into `.corral-next/corral.toml`, then run `corral-next config check`. Do not replace an existing workspace config. Choose `agy-pane` or `opencode-pane` when dispatching a real worker. `{prompt_ref}` gives the TUI an instruction to read the task's generated prompt. These are ordinary terminal sessions, not Pi hosts or structured ACP sessions. No profiles are installed automatically.

## Provider-free interactive smoke (Linux)

From the repo root, build and pass absolute paths to the candidate binaries. The smoke uses a private temporary board and a scripted peer, without herdr or provider credentials.

```sh
RUSTC_WRAPPER= cargo build -p corral-next -p corral-daemon --bin corral-next --bin corrald-next
(cd packages/corral-pi && bun install --frozen-lockfile)
candidate=$(mktemp -d)
bun build packages/corral-pi/src/cli.ts --compile --no-compile-autoload-dotenv \
  --no-compile-autoload-bunfig --outfile "$candidate/corral-pi"
python3 tools/acp-pilot/interactive-smoke.py \
  --corral-next "$PWD/target/debug/corral-next" --corrald-next "$PWD/target/debug/corrald-next" \
  --corral-pi "$candidate/corral-pi" --workbench
```

Omit `--workbench` to run only the Build and Code checkout and retained-transcript checks. The flag adds one Build turn covering the harness command and text upload, one-shot question, plan, context observation (not billable usage), checkout edit, and a client without workbench opt-in.

## Reproduce the live fixture checks

Run these opt-in commands only with installed, already-authenticated harnesses and `corral-next` on `PATH`. They may consume inference quota. They do not install anything or use the owner's board, and they suppress provider diagnostics and model text.

```sh
# Diagnostic: leave native mode unchanged. It may ask for permission and fail.
bash tools/acp-pilot/live-task.sh agy
# Require acknowledged native Auto mode before prompting, then verify the fix.
bash tools/acp-pilot/live-task.sh agy --mode auto
# Portability check in native defaults (not a release veto on provider login).
bash tools/acp-pilot/live-task.sh opencode
# Separate native skill run, not ACP or a bound Corral session.
bash tools/acp-pilot/native-smoke.sh --live
```

The coding driver puts the requested behavior and a fresh marker in the disposable task body, not in the prompt. It requires a completed turn, checks the on-disk source against three independent assertions, and checks the marker comment separately. The unset-mode run is diagnostic, not guaranteed green. The probe always denies ACP permission requests, including when a selected mode is verified. Passing the fixture does not prove which tool the model used or that its tools were sandboxed.

The native smoke copies the skill into a temporary project and creates a separate disposable board. It invokes `agy --sandbox -p '/corral …'` to read a fresh task title not present in the prompt. A second invocation is authorized to attach only the specified synthetic report. It checks for exactly one report on the board, then compares the independently retrieved bytes to the original in memory. It does not dispatch or claim a Corral session. Both drivers clean up their board and project; harness-managed session history is separate.

## Historical live evidence — 2026-11-28

These observations predate the explicit-mode and native smoke drivers above; they are not claims that those new invocations have passed.

| Installed harness | ACP v1 prompt in disposable directory | Skill + CLI on disposable board |
|---|---|---|
| Antigravity `agy` 1.5.19 | `agy acp --sandbox` returned exactly `ACP-PILOT-OK`, `end_turn`, zero permission requests | `agy --sandbox -p '/corral …'` returned a fresh task title that was not in the prompt. In a separate run it attached the specified synthetic report to `T-001`; the retrieved `T-001:1` matched the source bytes. |
| OpenCode 2.3.2 | `opencode acp` returned the same marker, `end_turn`, zero permission requests | Not exercised. |
| Codex CLI 0.172.0 | No `codex-acp` binary on PATH; no adapter installed for this check. | `codex exec --ephemeral` with the checkout-local skill returned a fresh task title that was not in the prompt. |

In a second ACP run with each harness, `--cancel-on-update --no-text` sent `session/cancel` on the first update. **Both agents** returned `cancelSent: true` and `stopReason: cancelled` before the deadline. This checks turn interruption, not crash recovery or worktree release. Neither cancellation run triggered a permission request.

### Board-backed coding task

The previous coding driver ran without specifying a mode. It checked the on-disk behavior but did not yet require the fresh task marker.

- **Antigravity: failed the coding task.** The client denied one live permission request; `agy` returned `end_turn`, but the first assertion still failed. The probe does not inspect the permission payload, so this does not identify which action needed approval. Supporting this workflow requires an owner-facing approval path rather than treating `end_turn` as task success.
- **OpenCode: passed the coding task.** Its turn returned `end_turn`, requested no ACP permissions, and the previously failing function passed all three assertions. An agent not requesting permission is not evidence that its tools are sandboxed.

The pane config fragment passed `corral-next config check` in a fresh workspace; interactive pane dispatch was not exercised. No tests ran against the owner's board.
