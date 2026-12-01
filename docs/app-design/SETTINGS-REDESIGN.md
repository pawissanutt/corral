# Settings redesign

Status: **accepted and built** (all four phases; see [Implementation notes](#implementation-notes)).
Mockup: [`mockup/settings.html`](mockup/settings.html) (open from `file://`; no daemon,
sample data). The app's behaviour is described in `apps/corral-app/AGENTS.md` and the
[configuration guide](../guide/configuration.md); where they differ from this document,
they win.

## Why

Settings grew one part at a time as the engine grew. Each part is careful on its own, but
the whole follows the shape of `corral.toml` rather than the questions an owner brings.

| Today | Effect |
|---|---|
| Six peer sections mix three scopes: this device (General, Connection, Notifications), the host (This daemon, Devices) and the workspace (Configuration). | The workspace's whole engine sits behind one entry that looks no more important than Notifications. |
| Configuration is a ten-tab strip in file order: Workspace, Projects, Profiles, Harnesses, Routing, Artifacts, Extensions, File, Automations, Configs. | It scrolls sideways on a phone and an 80-column terminal; File sits mid-strip; the tabs name TOML tables, not tasks. |
| "Who runs what" is spread over five places: `[defaults].profile` under Workspace, a project's `profile` under Projects, `[[routing]]` under Routing, `[startup]` under *Harnesses › Pi › App startup*, `review_child` and children under Configs. | No screen answers "what model will my next Build, Ask, task or review use?". |
| Profile → harness, profile → config, config → child profiles, routing rule → profile are edges the owner assembles by hopping tabs. | Removing or renaming a profile is risky; Remove lists references only after you ask. |
| "Routing" names two unrelated things: board `[[routing]]` (engine-matched, deterministic) and a config's delegation routes (text the parent model judges). | Owners read one as the other. |
| Two save models: the document draft with a pinned save bar, and immediate saves for Skills, Hosted tools and App startup. Skills and Hosted tools appear only after the config is saved. | The owner cannot tell what Save covers; a new config must be saved before it can be finished. |
| Field labels are keys (`max_bytes`, `service_tier`, `auto_dispatch`). Inheritance shows per field; no view shows a profile's resolved values or where each came from. | The screen reads like a TOML editor with nicer inputs. |

## Goals and non-goals

Goals: group by scope; answer "who runs what" on one screen; make the profile the unit of
agent setup, with its references visible; one save model; findable settings with human
labels; a landing page that says what needs attention.

Non-goals: changing `corral.toml`'s shape or the engine's semantics; hiding the file (File
stays, one click away); a wizard that replaces the editor. The file set, comments and
unknown tables keep surviving edits exactly as `document.rs` does today.

## Information architecture

Settings keeps its place at the foot of the sidebar. Its sections become three labelled
groups. Workspace sections share one draft and one save bar; device and access sections
save as they do now.

| Group | Section | Contents (from today's parts) |
|---|---|---|
| Workspace | **Overview** | new: health and setup checklist (below) |
| | **Agents** | Who runs what; Profiles; Capability sets (today's Configs, with Skills, Hosted tools, MCP and delegation); Runtimes (today's Harnesses, incl. ACP opt-in); Task routing (today's Routing, with the tester) |
| | **Projects** | today's Projects |
| | **Automations** | today's Automations |
| | **Extensions** | today's Extensions |
| | **Advanced** | Limits and board defaults (today's Workspace, minus `defaults.profile`, which moves to Who runs what), Artifacts, File |
| This device | **General** | today's General, minus Appearance |
| | **Appearance** | today's appearance editor, promoted to its own section |
| | **Notifications** | today's Notifications |
| | **Connection** | today's Connection |
| Access | **Devices** | today's Devices |
| | **This daemon** | today's This daemon |

Twelve sections, each short. No section has more than five sub-tabs (Agents), and those
are nouns the owner uses. The desktop sidebar shows group headings; the folded rail and the
terminal show the sections' short names under a group rule; the phone's Settings root is
a grouped list.

Addresses: `settings/<section>[/<sub>[/<entry>]][#<key>]`, e.g.
`settings/agents/profiles/worker#model`. Today's slugs (`config`, `general`) redirect to
their new homes, so stored preferences and links keep working.

## Overview

The landing page of Settings. Three blocks, each line one fact with at most one action:

1. **Needs attention** (empty state: "Nothing needs you"). Sources, all already served or
   computable from the draft: the file on disk does not parse (`SettingsSnapshot.problem`);
   a harness not found (`harness_facts`); an ACP profile never probed or failing
   (`acp_probes`); an extension with `last_error` or skipped events; an automation with an
   `error`; no project registered; Build has no default profile; a routing rule that is never
   reached; a profile no one uses (info, not warning); the daemon lacks a capability the app
   needs (e.g. `config.configs.v1`). Each line names the fix and opens the field.
2. **Who runs what**: the same table as Agents' first tab, read-only, one line per role.
3. **This workspace**: projects, running limit, connected devices, daemon host and version.

## Agents

### Who runs what

One table, one row per job, in the order the engine resolves it:

| Job | Comes from | Today's key |
|---|---|---|
| Ask and Chat | profile | `startup.ask_profile` |
| Build (app) | profile, or none | `startup.build_profile` (inherits `startup.profile`; `""` suppresses) |
| Terminal chat, Build, Code | profile | `startup.profile` |
| Task workers | dispatch choice → task → first matching rule → project → workspace default | `[[routing]]`, `projects.<k>.profile`, `defaults.profile` |
| Build review | `review_child` of the Build profile's config, else `default` | `configs.<c>.delegation.review_child` |

Each row shows the resolved profile, its harness, model and effort, and a *from* chip
(`set here`, `inherited from startup.profile`, `built-in`). Changing a row edits that key in
the draft. The task-worker row expands into the routing order with a link to Task routing.
Pickers for jobs only Pi runs (Ask and Chat, terminal sessions, Build review) list other
profiles disabled with "needs Pi", per each kind's jobs (`model/settings/kinds.rs`).

### Profiles

The list beside the profile, as today, plus:

- **Used by**, always visible: startup roles, routing rules, projects, the workspace default,
  configs that list it as a child or reviewer. Each opens its source. Remove and Rename
  offer to update the references in the same draft ("Rename and update 4 references").
  Only keys that name the profile count and are rewritten; an inherited use (Build
  following `startup.profile`) is shown under Used by but follows its source.
- **Resolved** toggle: every field with its effective value and source — own value,
  `extends <parent>`, a file of the set (`config/agents.toml`), or corral's built-in. This
  is what `corral-next profiles resolve` prints, shown in place.
- **Capabilities** line for Pi profiles: the config's MCP servers, skills on or off, hosted
  tools, web, children. A profile without a config says plainly what it loses ("no MCP, no
  repository skills, no `task` tool"), since that is the guide's sharpest edge.
- Basic (harness, model, effort, config, description) shown; Advanced (args, mode,
  fallback, service tier, extends) folded with a count of set values.
- **New from preset**: Fast explorer, Implementer, Deep reviewer, Read-only tracer, each a
  draft profile (and config, when asked) the owner edits before saving.

### Capability sets (configs)

Today's Configs part, renamed in the UI to say what a config is; the TOML stays
`[configs.<name>]` and the mono key is shown under the title. Sub-sections: MCP servers,
Skills, Hosted tools, Delegation, Other settings tables. Skills and Hosted tools can be
edited for an unsaved config: their edits join the draft and are sent with Save (see Save
model). Delegation routes are labelled **Delegation hints** with the note "the parent
agent reads these in order; they are guidance, not rules", which separates them from Task
routing.

### Runtimes (harnesses)

Today's Harnesses catalog with detection facts, plus the ACP opt-in. App startup defaults
move out to Who runs what. Each runtime lists the profiles that use it.

### Task routing and the tester

Today's Routing part (order, rules, Edit, Move up/down) plus a tester above the rules:
the owner types or picks a task (title, kind, size, difficulty, project, tags) and sees
every step of the order with ✓ or ✗, the rule that matched, the profile it picks and, when
routing labels are configured, the label check. It runs against the **draft**, so the owner
can test before saving. Rules never reached are struck through, as today.

To avoid a second implementation of the engine's order, the tester should ask corrald
(new read-only `config.route_preview` taking a draft revision or text and a sample task;
engine `Config::resolve_worker_route`). The app's `routing.rs` mirror stays for row hints.
Delegation hints get no tester: their matching is a model's judgement.

## Save model

- **One draft for all Workspace sections.** Every edit, including Skills switches, Hosted
  tools routes and startup defaults, joins the draft. The pinned bar reads "3 unsaved
  changes in 2 files · Review · Discard · Save". A change is one changed key, or one added
  or removed entry (a profile, config or routing rule) counted once.
- **Review** opens a diff per file of the set (corral.toml, `config/*.toml`), each hunk
  linking back to its field. Save sends the draft once, as today; a refusal keeps the
  reasons on their fields.
- **Live check**: while editing, a debounced, read-only check against the draft marks
  problems on fields before Save (new `config.check` taking draft text, the same validation
  as `corral-next config check`). Until corrald serves it, the app keeps today's
  refuse-on-save behaviour.
- **Changed elsewhere** stays as today: a banner with Read again; a conflicting save is
  refused with the revision.
- Skills and hosted tools are staged as draft edits even where their RPCs save immediately
  today; where a daemon is too old to accept them in the draft, the section says so and
  keeps today's immediate save with its own confirmation.
- Device and access sections keep immediate changes; they are not part of the file.

## Search, labels and deep links

- A search field at the top of the Settings navigation (and `Ctrl K` › "Setting…") matches
  labels, keys, notes and values across all sections, listing hits as *Section › Field*
  with the key in mono. Enter opens the field and focuses it.
- Labels are plain words with the key beneath in mono: **Running tasks at once** /
  `limits.running`; **Start Ready tasks automatically** / `defaults.auto_dispatch`.
  The label catalogue lives beside `form.rs`' fields, one place for words and keys.
- Notes explain the effect, not the type; inherited values read "Inherits 4 from built-in".
- Every field has a copyable deep link (`settings/advanced#limits.running`).

## Forms

| Rule | Desktop / web | Phone | Terminal |
|---|---|---|---|
| Navigation | grouped sidebar list; Agents sub-tabs as a segmented strip of five | grouped root list; Agents is a pushed list of its five parts | sections under group rules; sub-tabs as `[1-5]` keys |
| Profiles | list beside profile from 640 pt | list, then profile pushed | list above, profile below |
| Save bar | pinned under the body | replaces the tab bar while dirty | footer line `3 unsaved · r review · s save · d discard` |
| Diff review | modal sheet, files as tabs | full-screen page | full-screen view, `n`/`p` per hunk |
| Search | field atop the sidebar, `/` in Settings | search row atop the root list | `/` in Settings |

## Phasing

1. **Structure** (app only, no protocol change): grouped sections, Advanced, Appearance
   promoted, address redirects, Agents with today's parts as sub-tabs, Who runs what
   (draft-computed), Used by, readable labels with keys, Overview from served facts.
2. **Clarity** (app only): Resolved view, capabilities line, Delegation hints wording,
   presets, settings search and field deep links.
3. **Save model** (protocol): staging skills, hosted tools and startup into the draft, the
   per-file diff review, `config.check` on draft text.
4. **Routing tester** (protocol): `config.route_preview` and the tester UI.

Each phase lands alone; phase 1 removes the ten-tab strip and is the largest single win.

## Open questions

- Should Capability sets keep the name "Configs" in the UI to match the TOML and the guide?
  The mockup uses "Capability sets" with `[configs.*]` beneath.
- Does Overview replace Settings' default landing, or does Settings reopen the last
  section as today (`corral.settings` preference)? Proposal: last section, Overview first
  on a fresh device.
- What does Ask and Chat use when `startup.ask_profile` is absent? The guide does not say;
  the app reads corrald's `SettingsSnapshot.ask_chat_profile`. Who runs what should show
  that served value and its source, which the mockup labels only "built-in".
- The mockup's tester evaluates rules in the page; the target asks corrald
  (`config.route_preview`), as above.
- Should routing labels (`[routing_labels.<label>]`) get their own editor under Task routing? Today
  only the board shows them.

## Implementation notes

Where the build differs from the text above:

- Desktop search hits replace the sidebar's section list rather than opening a popover;
  the phone searches from a row atop the grouped list.
- The routing tester asks corrald (`config.route_preview`); the sample preview answers
  with the app's routing mirror, whose title patterns match plain words only.
- Review in a terminal uses buttons and Tab; `r`, `s`, `d`, `n` and `p` are not bound,
  because `r` and `s` are global place keys.
- Remove lists a profile's uses but does not offer to point them at another profile.
- The Overview badge appears once the file has been read.
- Skills for an unsaved capability set are listed against a saved config with the same
  skill folders; with none, the draft's switched-off skills are listed with Turn on.
- Who runs what's Build review row also adds the reviewer to the set's `children`, as the
  configuration guide requires.
