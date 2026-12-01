---
name: corral-config
description: Discover, propose and recover an owner-requested Corral workspace configuration change through the CLI and owner review.
---
# Corral configuration proposals

Use only for an explicit request from the owner in the current interactive conversation. A skill
is not permission; an unattended trigger, notification or agent message is not an owner request.
Stay on the bound workspace (`CORRAL_NEXT_ROOT`); do not retarget it. Ask if the intended setting,
value, automation scope or consequences are unclear. This workflow does not cover credentials,
device-local preferences, MCP or model tools. Project registration is a separate direct operation;
follow its existing authorization and runbook instead of proposing it here.

1. Discover with `"$CORRAL" config describe` and, for a particular catalog key,
   `"$CORRAL" config describe <key>`. Use `"$CORRAL" --json config describe` for structured
   output; global `--json` also works with propose and status. The compatible daemon's catalog is
   authoritative: follow its fields, operations, descriptions and bounds, not a list of recipes.
   If the CLI or daemon is incompatible or returns unsupported, explain that to the owner; do not
   fall back to raw config writes or another interface.
2. Write a new scratch JSON file outside protected config and board state. The v1 envelope
   has a unique `submission` (1–80 ASCII letters, digits, hyphen or underscore) and `change_set`
   with `version: 1` and an `edits` array. Each edit is tagged by `field`; scalar edits use a
   `value`, including explicit `null` to remove an override where the catalog permits it. Do not
   add an `operation` key. For example, substituting the owner's requested value and a fresh token:

   ```json
   {
     "submission": "unique-owner-request-token",
     "change_set": {
       "version": 1,
       "edits": [{"field": "limits.running", "value": 3}]
     }
   }
   ```

   The catalog sets edit count and byte bounds; scratch files are at most 64 KiB. For an eligible
   automation request, `automation.agents` edits have `id`, existing automation-capable `profile`,
   and full `instructions`; `automation.rules` edits have `id`, `agent`, `enabled`, and `trigger`.
   The rule must reference an agent created in the same change set. IDs start with a lowercase
   letter and contain at most 40 lowercase letters, digits, underscores or hyphens. Check
   `"$CORRAL" config describe automation.rules` and use only triggers advertised by the connected
   daemon. The `trigger` object has these v1 shapes when advertised:

   - Blocked event: `{"kind":"blocked"}`.
   - UTC cron: `{"kind":"utc_cron","expression":"0 9 * * *"}` (five numeric fields).
   - Anchored UTC interval, for example exactly every 48 hours:
     `{"kind":"utc_interval","every_hours":48,"anchor":"2026-02-27T09:00:00Z"}`.
     Use a positive integer for `every_hours` and the owner's intended UTC start minute for
     `anchor`, in the exact form `YYYY-MM-DDTHH:MM:00Z` (zero seconds, literal `Z`).

   If the daemon does not advertise the requested trigger (including an older daemon without
   anchored UTC intervals), report it as unsupported. Do not substitute cron or otherwise
   approximate an exact cadence. There is no historical catch-up. Propose automation only within
   the owner's explicit request. Explain that an enabled rule may schedule after saving and that
   instructions do not enforce permissions. Never grant authority or enable anything automatically.
3. Submit once with `"$CORRAL" config propose --file <scratch.json>`. Use normal bash and obey
   existing `bash_rules`: if host approval is required, retry the exact tool call only after host
   approval; on denial, timeout or unavailable approval stop. Never evade a denial through another
   spelling, tool or lower-level call. Owner review is separate from shell authorization: do not
   apply, decide, use `--yes`, or grant approval on the owner's behalf. Keep the scratch file and
   submission token unchanged to recover an uncertain submission; retry the same file on the same
   board rather than making a new proposal. The daemon retains tokens for seven days after the
   original expiry; retrying after retention can create a new proposal. If the original inputs
   are lost or retention may have elapsed, report uncertainty instead of resubmitting.
4. Report the proposal ID and outcome; the owner reviews the exact effect in the owner interface.
   A `pending` response means awaiting owner review, not saved or enabled. End the turn; do not
   wait or poll. When the owner asks later, use `"$CORRAL" config status <id>` once. Only a
   matching ID with `saved` and its saved revision is a saved receipt; never say a change is
   enabled before that receipt. It proves what was saved at that revision, not what is enabled
   now or whether a rule has run. `stale` means the base changed, `rejected` means the owner declined,
   and `expired` means review time ran out; none is saved. For an intentional new proposal after
   stale or expiry, rediscover and confirm the current request, then use a fresh token. `invalid`
   means the input or change was refused as invalid; correct it only within the owner's request.
   `unsupported` means the capability or setting is unavailable; `not_found`, `refused`, and
   `unavailable` also need reporting as returned, not reinterpretation as success.

Do not edit `.corral-next` configuration directly, use generic config writes as a fallback,
make unrelated board changes, or invoke new MCP/model tools. Review may reveal effects beyond the edited
setting, including existing Facts providers running after save; let the owner decide.
