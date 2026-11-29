# Task metadata in corral-next

Size, difficulty and tags are optional. They do not set task kind, status or priority.

| Field | How to choose |
| --- | --- |
| Size | Estimate the amount of work: `xs` for a tiny contained change, `s` for a small change, `m` for a typical bounded task, `l` for substantial work across several pieces, `xl` for a large effort that may benefit from splitting. |
| Difficulty | Estimate technical complexity or uncertainty: `routine` when the approach is known, `standard` when it takes some investigation or judgment, `hard` when there are difficult constraints or substantial unknowns. A tiny hard fix and a large routine migration are both possible. |
| Tags | Add labels that help find related work. Built-in suggestions are `accessibility`, `bug`, `dependencies`, `documentation`, `performance` and `testing`. No registry or configuration is needed to add a custom label. |

Tags are exact and case-sensitive. Both kinds can appear on the same task. Internal spaces
and punctuation are allowed; empty labels, surrounding whitespace and control characters are
rejected. Exact duplicates are kept once, in first-appearance order. `Payments` and `payments`
are different tags. Tags are inert for routing unless the workspace opts into a routing menu
and the tag appears in that menu.

In Corral App, use **New task** or **More → Edit**. Pick size and difficulty independently,
or leave either unset. Pick a suggested tag, or type a custom label and press **Add** or save
the form. Remove labels you no longer want. The task list and detail show the saved values.
In the Tasks filter, use
`tag:performance` or `tag:"Payments, EU"` to match an exact label. Multiple terms must all
match. Use `size:unset` or `difficulty:unset` to find tasks missing an estimate.

```sh
corral-next new 'Investigate a slow EU checkout' --body-file checkout.md \
  --size s --difficulty hard --tag performance --tag 'Payments, EU'
corral-next edit T-042 --size m --difficulty standard --tag 'Payments, EU'
corral-next edit T-042 --size= --difficulty= --clear-tags
corral-next list
corral-next show T-042 --json
```

On edit, one or more `--tag` flags replace the tag list. Include labels you want to keep;
use `--clear-tags` to remove them all. Omitting a field leaves it unchanged. `--size=` and
`--difficulty=` clear their respective estimates. Existing tasks with no estimates stay unset;
legacy exports retain size and difficulty when recorded.

## Routing

`[[routing]]` can match `difficulty = ["routine", "standard", "hard"]` (use any subset)
independently of `size = ["xs", "s", "m", "l", "xl"]`. Values within each list are alternatives;
when both lists are nonempty, the task must match both. An unset task field doesn't match a
nonempty list for that field. Omitted and empty lists don't constrain that field, so existing
rules match as before. First matching rule wins. A dispatch `--profile` takes precedence over
a saved task profile; either bypasses label selection and the routing rules.

### Opt-in workspace routing labels

Omit `[routing_labels]` from `.corral-next/corral.toml` to keep legacy routing. To enable it,
define `general` for ordinary work and any specialist labels your workspace needs:

```toml
[routing_labels.general]
description = "Ordinary work without a specialist deliverable"

[routing_labels.ui]
description = "Work whose primary deliverable is a user-facing interface change"
aliases = ["UI"]

[[routing]]
label = "ui"
difficulty = ["routine"]
profile = "ui-routine"

[[routing]]
label = "ui"
profile = "ui-standard"
```

The example assumes the named profiles already exist. Choose a label by the primary
acceptance criterion, not the title or files touched. Use the existing task tags (for example,
`--tag ui --tag bug`). Canonical labels and aliases match exactly and case-sensitively;
`ui` and `UI` together count as one choice, while `ui` and `general` conflict. A tag cannot
belong to two choices. Tags outside the menu remain searchable and never affect the route.
Readback always carries labels, aliases and profile names exactly, so the workspace config
limits their size: a profile name is at most 256 bytes, and one label's name, description and
aliases together take at most 24 KiB as JSON. `corral-next config check` reports any entry over
those limits.

Rule `label` values must use canonical names, not aliases. A specialist can only match rules
for its label, in order, with all other rule conditions still applying. If none matches,
fresh dispatch refuses instead of falling back to an ordinary profile. An explicit `general`
choice uses ordered rules with no `label` or with `label = "general"`, then the project and
workspace defaults. With the menu enabled and no override, missing or conflicting choices
block fresh dispatch; tasks can still be filed without a routing choice.

### Reading the menu and the predicted route

Every filing surface offers the same engine-provided menu and prediction:

- **CLI:** `corral-next routing` lists each label with its description and aliases.
  Add draft flags (`--title`, `-p`, `--kind`, `--size`, `--difficulty`, repeated `--tag`,
  `--profile`) to see the route the engine would choose. `--json` returns `labels`
  (`null` when the menu is disabled) and `route`. `new` and `show` print the
  `Predicted worker` or `Worker routing blocked` line (`worker_route` in JSON).
- **Corral App:** **New task** and **More → Edit** list the menu under the form. The
  daemon's prediction (`route.preview`) updates as you edit. A board-plan confirmation shows
  each proposed task's route and the menu.
- **Board proposals:** `board-plan check` returns the menu and one route per task. In an
  enabled workspace, the `board_plan` tool rejects a proposal with a blocked route and
  lists the menu. The proposal-only `kind` requirement applies only while the menu is
  disabled.

A preview predicts a fresh worker under the current config. It is not a record of a launch;
a run's actual profile is shown on the run. Clients display the engine's decision and never
match labels themselves.

For a per-task external harness trial, [choose an ACP profile at dispatch](external-harnesses.md#dispatch-a-task-worker)
without changing routing. To inspect a task or attach an approved artifact from an agent you
started yourself, use the [opt-in Corral skill and CLI workflow](native-agent-skill.md) instead.

## Agent filing

Before filing, check `corral-next list --all --json` for likely duplicates (including Done and
Dropped tasks) and inspect matches with `corral-next show <id> --json`. Reuse existing work
where appropriate and file unrelated problems separately.

Use this Markdown outline for every new task, including Ideas and follow-ups:

```markdown
## Problem / Goal
What needs to change and why.

## Observed vs Expected
What you observed and what should happen instead.

## Repro steps (bugs only)
The smallest known sequence, or what has yet to be reproduced.

## Acceptance criteria
- An observable check that would show the work is complete.

## Relevant files / starting points
Paths, symbols, logs or related tasks to inspect first.

## Open questions / unknowns
What still needs confirmation. Label guesses and explain any omitted fields.
```

Pass the body with `new --body-file <spec.md>` so it is present from creation, not a later
comment. Include a best-effort size from actual scope, a separate difficulty, and relevant tags.
Use applicable built-ins or exact existing custom labels. If `corral-next routing` lists a
menu, add exactly one routing label. Choose it by the primary acceptance criterion, not
by keywords in the title or the files touched. For example, wrapping a long question so it
reads in full in the app is UI work. Delivering a submitted answer exactly once is not UI
work just because the task mentions a dialog. Don't pick `general` by default for unclear
work, and don't set a worker profile to force a route. Check the `Predicted worker` line
that `new` prints; a clear choice needs no extra owner confirmation. Omit a field only if the owner asks
or it genuinely cannot be assessed; say why in the body. Verify the result with `show <id> --json`.
Previewed plan fields carry into confirmed filing; filing follow-on work does not authorize
rewriting metadata on existing tasks.
