# Register a Corral project: assistant runbook

Use this runbook only when the owner explicitly asks in the current conversation to register an
**existing Git checkout** on their current Corral board. Registration does not create or clone a
repo, initialize a workspace, run a gate, file tasks, or ask the scheduler to start or land work.
It leaves workspace automation defaults unchanged. For an owner-requested eligible workspace
configuration change instead, use the assistant's `corral-config` proposal skill: that workflow
requires separate owner review and does not replace or authorize project registration.

## 1. Preflight the workspace, checkout and key

- Identify the intended board: the workspace root contains `.corral-next/corral.toml`. A managed
  assistant is bound to `CORRAL_NEXT_ROOT`; do not retarget it. Use an explicit `--root` in the
  command so the owner can see exactly which board is affected. `corral-next init` is not part of
  registration.
- Check command availability without changing anything. In an assistant shell, use the configured
  executable (`"$CORRAL"`); in a terminal, use `corral-next`:

  ```bash
  "$CORRAL" --version
  "$CORRAL" project add --help
  ```

  Help checks the CLI only. Registration also needs a compatible daemon running on the workspace's
  local socket. If the CLI, daemon or shell capability is unavailable, see the owner-only fallback.
- Verify the path is the Git checkout root (`git -C /path/to/checkout rev-parse --show-toplevel`),
  not a subdirectory, bare repo, or parent of several repos. Relative project paths resolve from the
  **workspace root**, not the shell's current directory. Corral compares canonical paths (including
  aliases/symlinks) and saves a workspace-relative path when possible.
- Check saved projects in Settings or read the config without sharing unrelated values. Confirm
  a unique, case-sensitive key. A key cannot be blank, contain `:`, or look like `T-123`. Reuse an
  existing registration rather than adding an alias. Corral refuses to reuse a former key while
  open tasks still refer to it, so inherited automation cannot resume old work after registration.
- Confirm a local base branch with a commit. An explicit `--base` overrides `[defaults].base`.
  Otherwise Corral uses the workspace default, then Git's `origin/HEAD` branch name or symbolic
  `HEAD`. Discovery still requires an exact **local** branch; a SHA, tag, remote-only branch, or
  unborn branch is not enough. For a read-only branch check use
  `GIT_ALLOW_PROTOCOL='' git -C /path/to/checkout show-ref --verify refs/heads/BRANCH`.
  Registration also checks that the commit is present locally. Don't assume `main`, fetch,
  change checkouts, or create a branch to make registration pass.

## 2. Set only the options needed for onboarding

- Read the checkout's documented verification instructions. Use a literal `--gate='…'` per
  command line only if the owner wants Corral to run it on future candidates. A gate is executable
  configuration, not a command to evaluate now. If no gate is provided, the project has no
  configured gate.
- Select `--profile` (worker project preference) or `--reviewer` (review profile) only when needed
  and already defined in workspace `[profiles]`. Otherwise leave existing fallback and routing in
  effect; a worker preference is not a guarantee for a particular task.
- Check inherited `[defaults].auto_dispatch` and `auto_land`. If the defaults are unsuitable or
  any consequential setting is unclear, ask the owner before saving. Registration neither sets
  automation flags nor pauses existing daemon activity. Never silently enable or change automation.

## 3. Register once through the supported interface

```bash
"$CORRAL" --root /path/to/workspace project add example-app checkouts/example-app \
  --base trunk --gate='just check'
```

Substitute the verified key, path and options; the example values are not defaults. Use the normal
assistant `bash` tool. If workspace `bash_rules` require confirmation, wait for the host's approval in
`/questions` or the connected app and retry the **exact** tool call only after approval. Neither
ordinary chat nor `ask_user` substitutes for host confirmation. On denial, timeout or unavailable
approval, stop; do not change the shell spelling, use another tool, or send a lower-level request
as a workaround.

Expect **Added project** with the registered path, effective local base and inherited automation.
Global `--json` gives `status: "added"` or `"already_registered"` plus the saved settings. An exact
key/path match is read-only, and any supplied overrides are ignored. A conflicting key or checkout
gets a refusal, not a replacement.

## 4. Verify, report or hand off

1. Run `"$CORRAL" --root /path/to/workspace config check`. Confirm the registered key and path in
   **Settings → Configuration → Projects** or the project picker. `list` shows tasks and is not
   proof that an empty project is missing. Don't create a task just to verify registration.
2. Report whether the project was added or already present, its path, effective base, gate or lack
   of one, and notable inherited automation. If the response timed out, check Settings before
   deciding whether anything needs retrying.
3. On a stale-configuration refusal, reread the saved settings and recheck key, path, base and
   inherited settings before retrying within the owner's request. On other refusals, report the
   actual error and resolve any unclear settings with the owner. Never overwrite another project.
   If a saved Facts provider could run when System Maps refresh, the operation refuses. Ask the
   owner to review the provider and register through Settings; don't change the provider yourself.
4. **Owner-only fallback and rollback:** If the operation is unavailable, give the owner the prepared
   key, path and overrides. The owner can start the workspace daemon if needed and use
   **Settings → Configuration → Projects → Add project** to save the current revision.
   If registration needs undoing, check first for tasks or artifacts using its key and hand
   rollback to the owner in Settings. Do not delete any checkout, tasks, or
   artifacts. The assistant must not edit `.corral-next/corral.toml` directly or use generic config
   writes as a fallback.
