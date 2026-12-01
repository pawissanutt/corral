# Configuration

Configure the workspace engine and Pi profiles in the merged configuration file set.
See the [daemon guide](daemon.md) for browser and device access and the
[change-set API guide](config-change-sets.md) for assistant proposals and owner decisions.

## Register a project

Use **Settings → Configuration → Projects → Add project**, or register an existing Git
checkout with `corral-next --root <workspace> project add <key> <checkout>` against the local
workspace daemon. Saves use the current config revision; reload before retrying a conflict.
See the [assistant runbook](project-registration.md) for preflight, optional settings, and
owner approval and verification.

## Workspace profiles

Profiles in `.corral-next/corral.toml` can extend one other profile. The parent must
exist and must not itself extend another profile. A profile cannot extend itself.

```toml
[profiles.standard]
harness = "pi"
model = "openai-codex/gpt-6.2-sol"
effort = "medium"

[profiles.deep]
extends = "standard"
effort = "high"
description = "More deliberate implementation"
```

The child inherits `harness` and `args` when its own values are empty. It inherits
`model`, `effort`, `mode`, `fallback`, `service_tier` and `config` when those fields
are absent. Its own values take precedence. `extends` and `description` are never
inherited. Use `description` to say what a profile is for.

## External harness profiles (ACP)

Opt in under **Settings → Configuration → Harnesses** and use **Profiles** to inspect,
edit and probe the saved choices. See [ACP setup, launches and rollback](external-harnesses.md).
An ACP profile is a workspace `[profiles]` entry and does not use legacy runner wrappers. To keep your session in its native
harness instead, use the [opt-in skill and approved CLI artifact workflow](native-agent-skill.md).

## Running slots (`corral-next`)

In `.corral-next/corral.toml`, `[limits].running` caps the number of tasks in flight across
all projects (default `4`). An optional `[projects.<key>].running` also caps the tasks in
that project. Both count one slot per task in **Running**, **Blocked**, or **Review**,
not one per session or process.

A task holds its slot from dispatch through the gate, review, and landing pipeline, even
while waiting for owner approval with no session running. It frees the slot when it reaches
Done or Dropped, or is moved back to Backlog or Ready. Send-backs, retries, and replies
reuse the slot of a task that still holds one, even when the board is full. A retry from
outside those three statuses checks admission again. Ordinary dispatch and automation need
an available global and project slot. An owner can override either limit for one dispatch
with `corral-next dispatch <ID> --force` or the app’s forced dispatch action. The extra task
counts toward both limits. Moving into a slot-holding status still requires a free slot.

The limit bounds unfinished work, not just active workers. For example, with the default
limit, four tasks waiting in Review can prevent new dispatches even when no worker is
running. Clear stalled reviews or reconsider the cap if you need more coding work to start
while reviews wait; raising it also allows more unfinished work to accumulate.

## Gate command deadlines (`corral-next`)

Set `gate_timeout_seconds` under `[projects.<key>]` to a positive integer. Each
configured `gate` command gets its own wall-clock limit (default **1800 seconds**),
whether started explicitly, by the pipeline, or by landing after a rebase. It
includes compilation, waits and process cleanup; quiet output is not a timeout.
The default leaves room for cold builds above Corral's 600-second full-tier test
execution reference, which excludes preparation and compilation.

The task's Gate view and `corral-next show <task>` identify the current attempt,
command, elapsed time and deadline. On Linux, the owner can request **Cancel gate**
in the Gate view or run `corral-next cancel-gate <task> <attempt>`. Cancellation
addresses that exact attempt; if it has already settled, refresh rather than
substituting another ID. An accepted request is not confirmation that cleanup
finished. Corral keeps the gate, checkout and (during landing) repository leases
through process-tree teardown. The resulting failed check and partial log say
whether the gate timed out or was cancelled. Neither outcome lands the task or
starts a new gate automatically. Run a fresh gate rather than forcing an approval
through a stopped result.

Linux needs `close_range` (kernel 5.9+) and a readable `/proc` mounted in the
runner's PID namespace. Corral supervises
and reaps the command's descendants, including ones that change session or close
standard streams. Commands must not leave background daemons running; operations
handed off to an already running external service are outside the process tree.
If the runner disappears, the supervisor closes the tree before releasing its
leases. A busy database does not delay stopping the tree; the stop decision stays
pending until a writable observation records the failed check and partial log. If
cleanup cannot be established (for example, the supervisor itself was forcibly
killed), Corral shows cleanup pending and refuses new gates and affected
checkout or landing operations until it can confirm the tree has gone. Corral
does not signal process IDs saved by a previous runner. An exit
cannot be forced while the kernel itself is holding a process uninterruptibly.

Other platforms, including macOS, retain ordinary execution and detect the
wall-clock deadline, but do not offer active tree cancellation. A deadline there
cannot stop a live command: the result stays pending until the command and
inherited writers exit, and then records a timeout rather than a pass.

## Session wrappers (`corral-next`)

Set `wrap` in `[runner]` in `.corral-next/corral.toml` to run task sessions in another
local environment. A `[projects.<key>].wrap` replaces the workspace template for that
project. Omitting both leaves the launch command unchanged. The wrapper applies to worker
and reviewer launch commands in `process` and `herdr` mode, not to gate commands or
standalone Build sessions.

`{command}` is required (`corral-next config check` rejects a template without it). It
expands to the entire rendered harness line as one shell argument; use `sh -c {command}`
to run it inside the chosen environment. `{root}` is the workspace root, `{worktree}` is
the session's working directory, and `{dir}` is the run directory containing `prompt.md`.
Paths are absolute and shell-escaped, so no surrounding quotes are needed. Placeholders are
for ordinary shell arguments (or parts of arguments, such as `--volume {root}:{root}`),
not nested shell source inside command substitutions or here-documents. To try wrapping
without a container, use `wrap = "env FOO=1 sh -c {command}"`.

For example, with a local `corral-dev` image containing the selected harness, `sh` and Git,
and with Corral installed on the host at `/opt/corral/corral-next`:

```toml
[runner]
mode = "process"
wrap = """exec podman run --rm --init --userns=keep-id \\
  --volume {root}:{root} --volume {worktree}:{worktree} --workdir {worktree} \\
  --volume /opt/corral:/opt/corral:ro \\
  --env CORRAL_NEXT_ROOT --env CORRAL_TASK --env CORRAL_RUN --env CORRAL_ACTOR \\
  corral-dev sh -c {command}"""
```

Keep paths identical inside and outside the container: linked Git worktrees reference the
host checkout, and the generated prompt invokes `corral-next` by absolute path. Adjust the
binary mount to your installation and use an image that can run that binary. The root mount
makes the workspace state and run files available to `corral-next done`. Mount the source
checkout if it lives outside these mounts, and make a Git author identity available in the
container so `done` can commit changes. Podman doesn't forward project environment variables
automatically; add `--env NAME` for any the harness needs.

Run session management commands such as `corral-next stop` on the host. Keep the wrapper in
the foreground and ensure it forwards termination to the payload; `--rm` removes the container
when it exits, not on its own if the payload refuses to exit. In `herdr` mode, add `-it` for a
harness that needs a terminal and omit `exec` to keep the pane's shell after exit.

The example covers session placement and submission. The `done` CLI starts its detached
pipeline in the environment that invoked it, so automatic gates or reviewer placement from
inside a container need their usual tools and access there. If container exit interrupts that
helper, host `corral-next sync` can advance a submission still pending in Review.

The built-in `pi` harness can be wrapped: Corral adds its `--dir` and `--socket` arguments
before wrapping, and still uses the Unix socket for readiness and session control. For Podman,
install `corral-pi` in the image and add `--env CORRAL_FRESH`. Also bind-mount the host socket
directory at the same absolute path with the same user access (typically
`$XDG_RUNTIME_DIR/corral-next`, or `/tmp/corral-next-<uid>` if unset). Mount the directory,
not an individual socket file: Pi creates the socket at startup. Without that shared directory
Corral cannot connect to the wrapped host.

## Configs, servers and delegation

A Pi profile may name one reusable config. Definitions have no effect until selected.
A profile without a config has no MCP servers, repository or user skills, hosted tools,
web, `task` tool or configured bash rules beyond the host's fixed rules; only bundled
skills and project instructions such as `AGENTS.md` load. Role permissions still limit
access.

```toml
[mcp.servers.docs]
command = "docs-mcp"
tools = { search = "read" }

[configs.coding]
mcp = ["docs"]
build = { max_parallel = 3 }
skills = { user_dirs = ["~/.agents/skills"] }

[profiles.worker]
harness = "pi"
model = "openai-codex/gpt-6.2-sol"
config = "coding"

[profiles.trace]
harness = "pi"
model = "openai-codex/gpt-6-luna"
effort = "medium"
service_tier = "priority"
description = "Bounded read-only tracing"

[configs.coding.delegation]
children = ["trace"]
default_child = "trace"
mode = "proactive"

[[configs.coding.delegation.routes]]
match = "Trace a request through validation"
kind = "explore"
profile = "trace"
strategy = "prefer_child"
```

A config may extend one config that does not itself extend another. Its `mcp`,
`delegation` and each settings table replace the parent's whole value, not individual
nested keys. `mcp = []` removes inherited servers. Available settings tables are
`skills`, `hosted_tools`, `web`, `browser`, `lsp`, `fallback`, `bash_rules`, `hooks`,
`background_shell`, `llama_cpp`, `build` and `explore`. `build` accepts only
`max_parallel`; `explore` accepts only `max_turns` and `timeout_secs`. The Pi host
validates their contents. Configs and `service_tier` are Pi-only; priority tier requires
an `openai-codex/` model.

A session offers the `task` tool only when its config has a `delegation` table. An empty
table (`children = []`) names no children, so `task` can start only `default` children
where the role allows them: explore in Build, Code, worker and Ask sessions, and slice
or review in Build and Code. Reviewer sessions start no children. Workers still need a
named child for slice and review. Build's own review step does not depend
on the table: it uses `review_child`, else `default`. Repository and user skills load
only when the config has a `skills` table that does not set `enabled = false`.

Delegation lists allowed Pi child profiles. `default_child` and `review_child`, when
set, must be in `children`. Routes select `explore` or `slice` and a listed profile or
`default`. `strategy` is `when_delegating` (the default) or `prefer_child`. The parent
judges route text in order. `standard` is the default mode; `proactive` encourages earlier
bounded delegation. The parent starts children with `task` and collects them with
`agent_wait`. An explore task may use `focus = "code"` or `"docs"`. A child profile
supplies model settings, not extra permissions or its own config. Without a default child,
`default` uses the parent's launch model and the host's top-level effort default. See
[Build delegation](build-sessions.md#delegation).

## File set and migration

The set is `.corral-next/corral.toml` and regular, non-hidden `*.toml` files directly
in `.corral-next/config/`, sorted by name. Symlinks are excluded; there can be at most
64 files, each at most 256 KiB. Tables merge key by key; a non-table value set in two
files is an error naming both files. Arrays do not merge.

Use `corral-next config check` to validate the set, `corral-next config where <dotted.key>`
to find its source, and `corral-next config get <dotted.key> --json` to inspect the merged
value. An unset key returns exit 1 from `where` and JSON null from `get`. Use
`corral-next --root <root> profiles resolve <name> --json` to inspect a resolved profile,
or replace the name with `--startup terminal|build|ask` to inspect a startup selection.

For an existing installation, run `corral-next config migrate-profiles` to preview the
one-time migration, then add `--write` to apply it. It moves Pi settings into a shared
config, converts child profiles and delegation, startup defaults, ACP mode and project
review-neutral docs, and reports dropped role text and changes needing attention. The
shared config always gets a `delegation` table, so migrated sessions keep `task`. An
`[expert].model` without a provider stops the command until you supply
`--expert-provider <id>`; an `[explore].model` without one stops it until you write it as
`<provider>/<model>`.
Conflicting names require a decision rather than an automatic rename. An existing
`.corral-next/pi.toml` or `acp_mode` key is an error naming this migration command.

```toml
[startup]
profile = "worker"       # terminal chat, Build and Code
build_profile = "worker" # app Build; "" means no default
ask_profile = "worker"   # app Ask and Chat
```

When `build_profile` is absent it inherits `profile`; an empty string suppresses that
inheritance. See [startup defaults](corral-pi.md#defaults-for-app-launches).
