# Unified profiles

Status: **proposal**. No runtime changes in this document.

## Decisions

A profile is the one named answer to "which agent runs": harness, model settings and
configuration. Everything that starts an agent names a profile, and everything that ran
records the profile it resolved to.

The owner decided on 2026-11-30:

- **No workspace-wide agent configuration.** A profile's configuration is standalone:
  nothing applies to an agent unless its profile names it. This covers MCP, skills, hosted
  tools, fallback, limits and delegation. Configuration may be reusable and shared between
  profiles. This replaces the earlier answer of "selection only".
- **Delegation belongs to the profile**, not to the workspace.
- **`[build.profiles]` is retired by a one-time migration.** After it, the old table is a
  config error, not a deprecated alias.
- **Single-level `extends`.** A profile may extend one other profile.
- **One way to start a child.** `task` starts every child and `agent_wait` collects it. The
  `explore` and `corral_expert` tools are removed, not kept as wrappers.

Not changing: which harness may do which job (ACP reviewers, ACP chat and ACP automation
stay refused for their recorded reasons), role authority, and task routing rules.

## 1. What breaks the idea today

**Two namespaces share the word.** `corral.toml [profiles]` has `harness`, `model`,
`effort`, `args`, `fallback` and `acp_mode` (`crates/corral-engine/src/config/profile.rs`).
`pi.toml [build.profiles]` has `model`, `effort`, `description`, `role` and `service_tier`
(`packages/corral-pi/src/build/profiles.ts`). Neither can reference the other. The guides
have to say "this is a workspace `[profiles]` entry, not a Pi `[build.profiles]` child
profile" (`docs/guide/external-harnesses.md`).

**The wire contract carries both and mislabels one.** `BuildStart` has `harness_profile`
(an ACP workspace profile) and `profile`, documented as "a `[build.profiles]` name"
(`crates/corral-protocol/src/build.rs`). The daemon passes that `profile` to
`corral-pi --profile`, which looks it up in `corral.toml [profiles]` and requires
`harness = "pi"` (`buildProfileArgs` in `packages/corral-pi/src/build/profiles.ts`). The
comment and the behavior disagree.

**One table holds incompatible shapes.** An ACP profile forbids `args` and `fallback`, and
its `model` and `effort` are opaque agent option IDs, not Pi selectors. A command profile
needs `model_flag` and `effort_flag` on its harness. Which shape applies is inferred from
`acp_argv.is_some()` and from the harness being named `"pi"`.

**Eligibility is scattered.** `harness == "pi"` is compared as a string in
`config/profile.rs` (fallback), `config/automation.rs`, `dispatch.rs`, `review_verdict.rs`
and `crates/corral-daemon/src/assistant.rs`. ACP is refused separately for reviewers
(`review/eligibility.rs`), chat (`assistant.rs`) and automation (`config/automation.rs`).
A user harness that runs `corral-pi` under another name is not treated as Pi.

**Two resolvers.** The engine turns a profile into a command line (`render_command` in
`config.rs`). The Pi host parses the same table again in TypeScript (`buildProfileArgs`).

**Models are chosen outside profiles.** `[startup].model` (terminal default),
`[startup].build_model` (app Build default) and `[explore].model` are raw models.
`[startup].ask_profile` (app Ask default) is a profile name stored in `pi.toml` that points
into `corral.toml` (`crates/corral-engine/src/pi_startup.rs`,
`packages/corral-pi/src/build/launch.ts`). Ask defaults to a profile and Build to a model.

**Magic child names.** A child named `default` inherits the parent's model unless
`[build.profiles.default]` exists (`extensions/fleet/profiles.ts`). `build_review` uses a
child profile literally named `review` if one exists (`build/tools.ts`).

**Read-only children run two ways.** The `explore` tool already starts a fleet child
(`FleetRuntime.explore` in `extensions/fleet/runtime.ts`), but takes its model from
`[explore].model` and pins it to the parent's provider. `corral_expert` runs on a second
runtime (`AuxiliaryRuntime` in `extensions/subagent/runtime.ts`) with its model from
`[expert]`, also on the parent's provider. A Build parent does the same two jobs with
`task` and a named child profile on any approved provider. Worker and chat sessions already
have `task` with `kind = "explore"` next to the `explore` tool (`boundFleetSettings` in
`extensions/fleet/settings.ts`), so the same job has two entry points with different models.

**Effort means two things.** A `[build.profiles]` entry without `effort` asks Pi for `off`
(`childThinking`). A `[profiles]` entry without `effort` passes no flag and gets the
harness default.

**Configuration is global.** The Pi host derives abilities from the role and from
whole-workspace `pi.toml` tables: `[web]`, `[mcp]`, `[skills]`, `[bash_rules]`, `[hooks]`,
`[browser]`, `[expert]`, `[hosted_tools]`, `[fallback]` (`workspaceSettings` in
`packages/corral-pi/src/host/config.ts`). The child list and `[build.delegation]` are
workspace-wide too. Two profiles on the same harness cannot differ in any of it. Four host
messages still tell the owner to set `agent.capabilities.<role>.*`, the retired engine's
naming.

**Records are partial.** A run stores `profile`, `harness`, `model` and `effort`
(`crates/corral-types/src/lib.rs`), not `args`, `fallback` or mode. The Pi host receives
flags, never the profile name, and its session record stores neither.

**The word is used for other things too.** `SummaryProfile` (`host/summary.ts`) and
`ResearchProfile = "code" | "docs"` (`extensions/subagent/research.ts`) are unrelated.

## 2. Model

A profile is a harness, model settings and a config. Nothing else decides what an agent is.

| Table | Says | Scope |
|---|---|---|
| `[harnesses.<name>]` | How to launch an agent program and which jobs it can do | a definition |
| `[mcp.servers.<name>]` | How to reach one MCP server and which of its tools are allowed | a definition |
| `[configs.<name>]` | What an agent uses: MCP, skills, hosted tools, fallback, limits, delegation | reusable; applies only through a profile |
| `[profiles.<name>]` | Which agent: a harness, model settings and one config | the unit every launch names |

A definition is inert. A server that no config lists is used by no agent, and a config
that no profile names applies to no agent. There is no table whose contents reach an agent
without its profile saying so.

```toml
[harnesses.agy]
kind = "acp"
acp_argv = ["agy", "acp", "--sandbox"]

[mcp.servers.docs]
projects = ["corral"]
command = "docs-mcp"
tools = { search = "read" }

[configs.coding]
mcp = ["docs"]
skills = { user_dirs = ["~/.agents/skills"] }
hosted_tools = { web_search = "openai-codex/gpt-6-luna" }
fallback = { providers = { openai-codex = ["openai"] } }
build = { max_parallel = 3 }

[configs.coding.delegation]
children = ["trace", "architect"]
review_child = "sol-high"

[[configs.coding.delegation.routes]]
match = "Bounded read-only codebase exploration or execution-path tracing"
kind = "explore"
profile = "trace"
strategy = "prefer_child"

[configs.scout]
extends = "coding"
mcp = []

[profiles.sol]
harness = "pi"
model = "openai-codex/gpt-6.2-sol"
effort = "medium"
config = "coding"
description = "General non-UI implementation"

[profiles.sol-high]
extends = "sol"
effort = "high"

[profiles.trace]
harness = "pi"
model = "openai-codex/gpt-6-luna"
effort = "medium"
service_tier = "priority"
config = "scout"
description = "Bounded read-only codebase exploration"
```

### Configs

A config has the shape `pi.toml` has today, under a name. Its keys are today's tables:
`skills`, `hosted_tools`, `web`, `browser`, `lsp`, `fallback`, `bash_rules`, `hooks`,
`background_shell`, `llama_cpp`, `build` (for `max_parallel`) and `explore` (for
`max_turns` and `timeout_secs`), each with the fields it has now. Four things differ:

- `mcp` is a list of names from `[mcp.servers]`. A server's `projects` and per-tool
  `read`/`write` policy stay on its definition and still apply.
- `delegation` holds the child list, `default_child`, `review_child`, `mode` and `routes`.
  It replaces membership in `[build.profiles]` and the `[build.delegation]` table.
- `[startup]` is not in a config. It chooses a profile (section 3).
- `[expert]` and `[explore].model` are gone (section 3).

Rules:

- **A profile names one config or none.** A Pi profile without `config` gets the role's
  built-in tools and nothing optional: no MCP server, no user skill directory, no hosted
  tool, no provider fallback, no named child.
- **A config may extend one other config**, on the same rule as profiles: the parent's
  keys are copied and the child replaces them key by key at the top level. `mcp = []` in
  the child removes every server; it does not merge with the parent's list.
- **A profile does not override config keys inline.** A variation is another config that
  extends the first, so a config is always readable in one place.
- **The role is still the ceiling.** Effective setup = role ceiling ∩ the profile's config.
  A config never grants authority: a reviewer on any profile stays read-only, hooks stay
  worker-only, and required role procedures and the host's fixed bash rules always apply.
- **`config` is rejected on `acp` and `command` profiles.** Corral cannot enforce another
  harness's configuration, and saying so is better than accepting a table that does
  nothing. Their configuration is `mode` and `args`.

What is still outside a profile, and why:

| Outside | Why |
|---|---|
| `[harnesses]`, `[mcp.servers]` | Definitions. Inert until a profile or config names them. |
| `[defaults].profile`, `[projects]`, `[[routing]]`, `[automation]`, `[startup]` | Use sites. They choose a profile; they configure no agent. |
| Role ceilings, fixed bash rules, built-in skills, required role procedures | Host code, not configuration. |
| Logins | The credential store, not a config file. |
| Running slots, gates, runner, daemon | The board and engine, not an agent. |

### Files

Tables are the contract. Files are only grouping.

Corral reads `.corral-next/corral.toml` and every `*.toml` in `.corral-next/config/` as one
document. Tables merge key by key. A key set in two files is a config problem that names
both files. Arrays never merge, so a config's routes stay in one file, in one order. File
names carry no meaning.

```
.corral-next/
  corral.toml        board and engine: projects, limits, defaults, routing, daemon
  config/
    agents.toml      [harnesses] [profiles]
    configs.toml     [configs]
    mcp.toml         [mcp.servers]
```

That layout is a starting point, not a rule. One config can be spread by topic, with
`[configs.coding.skills]` in `skills.toml` and `[configs.coding.fallback]` in
`fallback.toml`, by moving tables between files with no schema or code change. Keeping
everything in one file is equally valid.

- **Reading.** The engine loads the set once, checks its own tables and every name that
  crosses files (a config's `mcp` against `[mcp.servers]`), and rejects a top-level table
  that neither the engine nor the Pi host owns. The Pi host gets its settings from the
  resolved profile, not from a path. Today about twenty Rust files and the Pi host name
  `corral.toml` or `pi.toml` directly.
- **Writing.** `config.get` and `config.put` carry one whole document and one revision
  today (`ConfigDocument` in `crates/corral-protocol/src/config.rs`). They gain a file
  name; each file keeps its own revision, and a put is checked against the merged set
  before it is written. An edit to one file no longer conflicts with an edit to another.
  A new entry goes to the file that already holds its table.
- **Finding.** A config problem names its file and line, `corral-next config where <key>`
  prints the file that sets a key, and the app shows it beside each entry. With more than
  one file these are required, not optional.

A change that spans two files is two writes. The candidate set is checked first, and an
interruption between the writes leaves a set the config check reports. `corral.toml` and
`pi.toml` already have this property through `[startup].ask_profile`.

The file model is independent of everything else here: no other section depends on which
file a table is in.

### Harness kind

`kind` is `"pi"`, `"acp"` or `"command"`. It is explicit on new harnesses and inferred for
existing ones: the built-in `pi` is `pi`, any harness with `acp_argv` is `acp`, the rest are
`command`. A user harness that wraps `corral-pi` sets `kind = "pi"` and is then treated as Pi
everywhere.

One table in the engine answers "may this kind do this job", with the refusal text that
exists today. It encodes current behavior exactly:

| Job | pi | acp | command |
|---|---|---|---|
| Task worker | yes | yes | yes |
| Task reviewer | yes | no | yes |
| Chat and Ask | yes | no | no |
| Automation agent | yes | no | no |
| Build or Code session | yes | yes | no |
| Child of a Build or worker | yes | no | no |

Every string comparison against `"pi"` and every `uses_acp` branch becomes a lookup in this
table. Relaxing a cell later is one edit with its own evidence.

### Profile fields

| Field | Applies to | Notes |
|---|---|---|
| `harness` | all | Required unless inherited through `extends`. |
| `extends` | all | One other profile. The parent must not itself extend. |
| `model`, `effort` | all | A Pi selector for `pi`; an opaque option ID for `acp`. |
| `mode` | acp | Replaces `acp_mode`. |
| `fallback`, `service_tier` | pi | `service_tier` keeps its current limit to explore children. |
| `config` | pi | The name of one `[configs.<name>]`. Absent means nothing optional. |
| `args` | pi, command | |
| `description` | all | What the profile is for; shown in pickers and to delegating parents. |

A field a kind does not accept is a config problem naming the profile and the field, as
today. `extends` copies the parent's fields, `config` included, and the child overrides
them key by key. A cycle, a missing parent or a two-level chain is a config problem.

Absent `effort` means the harness or model default everywhere.

A profile carries no prompt text. `[build.profiles].role` is removed without a
replacement: it reaches only Build `task` children (`assignment` in
`extensions/fleet/runtime.ts`), not worker or chat children, and it is a third place for
wording next to the kind's host prompt and the parent's brief. What a child should do
belongs in the brief; when to pick a profile belongs in its `description` and in route
`match` text; how a kind behaves belongs in the host prompt for that kind.

### One resolver

The engine resolves a name to a `ResolvedProfile`: `extends` applied on the profile and on
its config, server names replaced by their definitions, kind checked against the job,
fields validated. The Pi host stops parsing `[profiles]`, `[build.profiles]` and `pi.toml`
itself and reads the resolved profile from `corral-next profiles resolve --json`, the way
it already reads the startup setting through `corral-next pi-startup`.

## 3. Use sites

Unchanged: `[defaults].profile`, `[projects.<key>].profile` and `.reviewer`,
`[[routing]].profile`, `[automation.agents.<id>].profile`, the saved task override, and
`--profile` on `dispatch`, `retry` and `review`.

Changed:

| Today | After |
|---|---|
| `pi.toml [build.profiles.<name>]` | `[profiles.<name>]` |
| child offered because it sits in `[build.profiles]` | `children = ["trace", ...]` in a config's `delegation` |
| child named `default`, or `[build.profiles.default]` | keyword `default`; optional `default_child` |
| child named `review` | optional `review_child` |
| the `explore` and `corral_expert` tools | `task` with `kind = "explore"`, then `agent_wait` |
| `[explore].model`, pinned to the parent's provider | a profile, named by a delegation route |
| `[expert]`, on the parent's provider | a profile, named by a delegation route |
| `pi.toml [build.delegation]`, one for the workspace, Build only | `[configs.<name>.delegation]`, per profile, every role that delegates |
| every other `pi.toml` table, one for the workspace | the same key in `[configs.<name>]` |
| `[startup].build_model` | `[startup].build_profile` |
| `[startup].model` | `[startup].profile` |
| `BuildStart.harness_profile` and `.profile` | one `profile`; `model`, `effort`, `mode`, `fallback` stay as overrides |

Per-launch overrides stay: a model, effort or mode chosen at launch wins over the profile
for that session and is recorded as an override. Interactive sessions can still switch
models; the profile is their starting setup. Neither changes the session's config.

### Delegation

A session delegates under its profile's config: that config's `children`,
`default_child`, `review_child`, `mode` and `routes`. How an agent should delegate depends
on which agent it is: a route to a stronger model is pointless for a parent already
running that model, and a parent on one login may need children on the same login.

`children` is the explicit list of profiles a parent may delegate to. It bounds three
things that membership in `[build.profiles]` bounds today: the list shown to the parent,
the names a route may use, and the providers a worker loads for its children
(`childProfileProviders` in `host/capabilities.ts`).

- **The role still filters.** Each role sees its config's routes for the kinds it may
  start: Build all three, a worker `slice`, `review` and `explore`, chat `explore` and
  `review`. A reviewer starts none.
- **A child runs its own profile.** Its tools, MCP servers and skills come from its own
  profile's config under the ceiling of its kind (`slice`, `explore` or `review`), not
  from its parent. The keyword `default` runs the parent's profile, config included.
- **A child never delegates**, so the `delegation` key matters only for the profile a
  top-level session runs.
- **Limits are the parent's.** `build.max_parallel` and the `explore` ceilings come from
  the parent's config: they bound what a parent may spend on children.
- **`default` for explore.** A worker's `slice` and `review` children still require a
  named child and refuse `default` and raw models. An `explore` child may use `default` in
  every role, so a worker with no children can still explore on its own model, as the
  `explore` tool lets it today.

### One way to start a child

`task` is the only tool that starts a child and `agent_wait` collects its report.
Exploration and consultation are ordinary profiles that a route points at:

```toml
[profiles.architect]
harness = "pi"
model = "anthropic/claude-fable-5-2"
effort = "high"
config = "scout"
description = "Read-only consultation on hard design questions"

[[configs.coding.delegation.routes]]
match = "A hard design or diagnosis question that needs a stronger model's opinion"
kind = "explore"
profile = "architect"
```

| Today | After |
|---|---|
| `explore(prompt, effort)` | `task` with `kind = "explore"` and `effort`, then `agent_wait` |
| explore `profile` (`code` or `docs`) | `focus` on an explore child in `task` |
| explore `scope`, `starting_points`, `constraints` | part of the brief |
| `corral_expert(question, context, paths)` | `task` with `kind = "explore"` on a consult profile |
| the expert's fixed consult prompt | the host research prompt every explore child gets |
| `[expert] max_turns`, `timeout_secs`, `max_parallel` | removed; the explore ceilings apply |

`web_search` is not a child. It is one hosted request, stays in `AuxiliaryRuntime` and
takes its model from the config's `hosted_tools`. That runtime loses its explore and
expert branches.

What changes for a session:

- **Two calls instead of one.** A parent starts the child and then waits, or keeps working
  and receives the report as a message. Progress shows on the Agents panel, not in a tool
  card.
- **The profile's login is used.** A child on another provider bills that provider. Today a
  mismatched `[explore].model` silently falls back to the parent's model, and the expert
  cannot leave the parent's provider at all. A parent on local inference still never
  reaches a cloud login for a child.
- **Consultation is no longer chat-only.** `corral_expert` exists only in chat sessions.
  Any role that may start an explore child can use a consult profile its config lists.

### Two routers, one namespace

Both routers keep their own rules and name the same profiles.

- **Board routing** (`[[routing]]`) is the engine matching task metadata to a worker
  profile, after a dispatch override and a saved task override and before the project and
  workspace defaults (`resolve_worker_route`). A rule's profile is checked against the
  worker row of the eligibility table when the config is checked.
- **Delegation routing** (`[[configs.<name>.delegation.routes]]`) is the parent model, in
  any role that delegates, judging an assignment against each route's `match` text to pick
  a child kind and profile. A route's profile must be in that config's `children` or be
  `default`.

Board routing is workspace-wide by nature: it chooses the profile, so it cannot belong to
one. Delegation follows from that choice: the rule picks the worker's profile, and the
profile brings its config.

A setup that is defined twice today, once as a worker profile and once as a child profile
with the same model and effort, becomes one profile named by a routing rule and by a
delegation route. The routers are not merged: one is rule matching by the engine, the
other is judgment by a model.

## 4. Records

A run and a session store the profile name and the `ResolvedProfile` used at launch,
including overrides and the resolved config. The existing `profile`, `harness`, `model`
and `effort` columns stay as the queryable summary; the snapshot is one nullable JSON
column. The Pi host receives the profile name and writes it to its session record.

A row shows the name and marks it when today's profile of that name resolves differently
from the snapshot, so "same name, different agent" is visible.

## 5. Migration

`corral-next config migrate-profiles` prints its edits and applies them with `--write`
under the current config revisions. After it, every agent behaves as it does today.

- Today's `pi.toml` becomes one config, `[configs.main]`: each workspace table becomes the
  same key, `mcp` lists every defined server, and `[build.delegation]` becomes its
  `delegation` with fields unchanged. `[startup]` and the server definitions stay where
  they are.
- Every profile on a Pi harness gets `config = "main"`.
- Each `[build.profiles.<name>]` becomes `[profiles.<name>]` with `harness = "pi"` and
  `config = "main"`, and its name joins `children`. A `role` is dropped and its text
  printed, so the owner can move it into a route's `match` or a `description`.
- A migrated child without `effort` gets `effort = "off"`, preserving what it does today.
- `[build.profiles.default]` becomes `[profiles.build-default]` with
  `default_child = "build-default"`. `[build.profiles.review]` becomes
  `review_child = "review"`.
- `acp_mode` becomes `mode`. Startup models become profiles named after the model,
  reusing an existing profile when one resolves identically.
- `[explore].model` and `[expert].model` each become a profile in `children` with a route
  of `kind = "explore"` appended after the existing routes. Both are reported: the explore
  profile because a provider that differs from the parent's no longer falls back, the
  expert profile because its `[expert]` limits are dropped.
- A name present in both tables with different content stops the migration and lists both.
  Nothing is renamed automatically.

After the migration release, `[build.profiles]`, `acp_mode`, `[startup].model`,
`[startup].build_model`, `[explore].model`, `[expert]` and every workspace-level table a
config now holds are config errors that name this command, following the
`RemovedModelOption` precedent in `build/profiles.ts`.

## 6. Phases

Each phase lands on its own and leaves the system working. Until phase 6, the `pi.toml`
tables not yet moved stay workspace-wide.

1. **Kinds, eligibility and the resolver.** Add `kind`, the eligibility table, `extends`,
   `description` and `ResolvedProfile`. Replace the string comparisons. No config file
   changes meaning. Check: existing engine and daemon tests pass unchanged; one test per
   table row that is a refusal today.
2. **One namespace.** `profiles resolve`, `[configs.<name>]` holding `delegation` only,
   the profile `config` field, the migration command and the removal errors for
   `[build.profiles]` and `[build.delegation]`. The Pi host drops its two profile parsers
   and shows the delegation policy to workers and chat. Check: a migrated fixture resolves
   every child to the same provider, model, effort and tier as before.
3. **References and wire.** Startup names profiles; `BuildStart` takes one `profile`, with
   `harness_profile` accepted as an alias until the app follows.
4. **One way to start a child.** Add `focus` to explore children and allow `default` for
   them in workers. Remove the `explore` and `corral_expert` tools, `FleetRuntime.explore`,
   `[explore].model`, `[expert]` and the explore and expert branches of `AuxiliaryRuntime`.
   Check first: an explore child's report gives the parent the status, stop reason, depth
   and transcript reference the `explore` tool prints, and an explore child withholds from
   the parent everything `runAuxiliarySession` does; close any gap in the fleet path.
5. **Records.** The snapshot column, the profile name in the Pi session record, and the
   changed-since marker.
6. **Standalone configuration.** The remaining `pi.toml` tables move into configs, a child
   takes its settings from its own profile, the Pi host reads only the resolved profile,
   and the stale `agent.capabilities` messages are corrected. Check: a migrated fixture
   gives each role the same abilities and settings as before, and a profile with no
   config has none of the optional ones.
7. **App.** One Profiles screen showing kind, eligible jobs, config, what extends what and
   where each profile is used; a Configs screen replacing the workspace Skills, hosted
   tools and startup-model panels; every start sheet picks a profile first and offers
   overrides.
8. **Files.** The merged config set, per-file `config.get` and `config.put`,
   `config where`, file names in config problems and in the app. Check: one fixture
   resolves identically as one file and split into four.

Rename `SummaryProfile` and `ResearchProfile` in whichever phase touches those files.

## 7. Open questions

1. **Shape of reusable configuration.** Recommended and not yet confirmed: `[configs]` as
   above, one per profile, no inline overrides, single-level `extends`. The alternatives
   are a separate named set per topic (an MCP set, a skill set, a fallback set), which
   reuses more finely but gives a profile six references instead of one, and everything
   inline on the profile with sharing only through `extends`. The table name is open too:
   "config" also means the files and the `corral-next config` command.
2. **Settings that restrict.** Absent means none. For settings that add access that is the
   safe side. `bash_rules` and `hooks` restrict, so a profile without a config runs under
   the host's fixed bash rules only. Recommended: `config check` lists every launchable Pi
   profile that has no config, so it is a visible choice.
3. **Bare sessions.** A `corral-pi build` outside a workspace reads `.corral-next/pi.toml`
   at the Git top level without the `corral-next` binary. With one resolver in the engine
   it needs that binary to resolve profiles and configs. Recommended: require it, and a
   bare session without it runs the built-in `pi` profile with no config and says why. The
   alternative is a second resolver in TypeScript held to shared test vectors. Whether the
   two binaries always install together is not confirmed.
4. **Saving a raw model as a default.** The terminal startup picker saves a catalog model
   today. With `[startup].profile` it would save a profile. Recommended: the picker lists
   profiles first, a raw model remains a per-launch override, and "save as profile" creates
   one. This changes a daily interaction and needs the owner's agreement.
5. **Built-in profiles.** `omo`, `omp`, `claude`, `pi` and `generic` are profiles named
   after harnesses, and the built-in default is `omp-sol`. Whether to keep shipping them is
   separate from this design and not decided here.
6. **No prompt text in a profile.** Recommended, not yet confirmed by the owner. The cost
   is that a per-model nudge has no home; if one proves necessary it returns as a field
   that applies to every child of that profile in every role.
7. **File model.** Recommended and not yet confirmed: one merged set where files carry no
   meaning. The alternative is fixed files, one per topic, which is less code in the app
   but makes every later split a migration.

## Not audited

The app's Settings panels were checked only at `model/settings/profiles.rs`,
`harnesses.rs` and `pi_app_startup.rs`; phase 7 needs a full pass. The full list of
`pi.toml` tables was taken from `workspaceSettings` and the build settings parser, not
from a schema, so phase 6 starts by enumerating them. How a child's tools are derived
from its parent today (`parentLoadout` and `childLocalTools` in `host/session.ts`) was not
traced, and phase 6 changes it. The interaction between the saved startup preference
outside a workspace (`host/preferences.ts`) and model favorites was not traced. The
isolation of `runAuxiliarySession` and of a fleet explore child was not compared line by
line, nor whether an explore child's prompt frames file and log contents as untrusted
data the way the expert prompt does. `[expert]` has no guide today.
