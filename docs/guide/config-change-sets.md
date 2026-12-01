# Workspace config change sets (daemon API v1)

A change set is a reviewable proposal, not permission to write `.corral-next/`. The daemon advertises `config.change_sets.v1` in `welcome` when requested. Existing Settings saves and `project.add` are independent.

## Prepare and review

- `config.change_catalog` (`{}`) lists the supported fields, operations, and limits. Version 1 accepts 1–16 edits, up to 24 KiB of compact JSON in the edit array.
- `config.change_prepare` accepts `{ "submission": "<client token>", "change_set": { "version": 1, "edits": [...] } }`. Keep the same token (1–80 ASCII letters, digits, hyphens or underscores) when retrying the same typed submission. Use a new token for a new preview. The returned ID, state, expiry, and optional saved revision contain no config contents.
- `config.change_status` accepts `{ "id": "<proposal ID>" }` and returns the same status shape. IDs and submission tokens are scoped to the daemon's workspace. Pending proposals expire after one hour. A workspace can retain up to 16 active and 128 total proposals; completed outcomes and submission tokens are retained for seven days past the original expiry.
- `config.change_review` takes the ID and returns the sanitized diff, base and candidate revisions, and effects to an authenticated owner device. It includes the full proposed automation instructions. Render them as text, not commands or enforced permissions. Do not feed the review into an assistant transcript. An enabled interval rule can include `next_run_utc`: on a pending review this is the first scheduled slot if activated in the current UTC minute; on a saved review it is the first slot after the recorded activation boundary. Neither is a delivery promise, and only the owner review carries it.

Example edit array (illustrative only; it does not install or enable a rule):

```json
[
  {"field":"limits.running","value":5},
  {"field":"automation.agents","id":"scout","profile":"pi","instructions":"Report dependency changes for the specified checkout."},
  {"field":"automation.rules","id":"scout","agent":"scout","enabled":false,"trigger":{"kind":"utc_interval","every_hours":48,"anchor":"2026-02-27T09:00:00Z"}}
]
```

An explicit `null` removes the saved `limits.running` override (the inherited default is 4). A new rule must name an agent created in the same proposal and use exactly one trigger: `utc_interval` as above, `{"kind":"utc_cron","expression":"0 9 * * 1"}`, or `{"kind":"blocked"}`. See [Automating board work](automations.md) for timing and validation. Agent and rule IDs are create-only, not upserts. A mixed edit goes into one TOML file so publication is atomic: use the file that owns an existing `limits.running` override, or the main file otherwise. Unsupported layouts, invalid workspace configuration, and edits outside the catalog require separate owner action. Preparation runs validation only; it does not save configuration, start a rule, or nudge sync.

## Owner decision and recovery

In the Corral app, a conversation whose `config propose` or `config status` output names a proposal ID shows it above the composer with its state; Review opens the daemon's review in one sheet with Reject and Apply while it is pending, and the saved receipt afterwards. The line comes back after a reload or reconnect, so the owner can decide after the assistant's turn has ended. In a Pi assistant's terminal the pane notes the reported ID and state and points to that app review; Pi never reviews or decides a proposal.

An attached owner app connection uses `config.change_decide` with `{ "id": "<proposal ID>", "decision": "apply" }` or `"reject"`. No replacement edits, revision override, or approval field is accepted. The trusted surfaces must show the daemon review before submitting a decision. The CLI's unattached Unix connection can prepare and check status but cannot review or decide. This uses existing local enrollment and authenticated Noise device sessions; it is **not** isolation from hostile same-UID processes, which already have access to local owner services and files. Existing shell and file permissions still apply.

An apply rechecks the original saved revision and its daemon save generation, the physical snapshot, and the exact candidate, then uses the usual validation, automation activation fence, and locked atomic writer. Even if a later Settings save restores the original bytes, a stale proposal requires a new preview and decision. Rejection and expiry do not write configuration. The first terminal result is returned on repeated decisions. A saved receipt identifies the revision that was published, not necessarily today's current config, and does not mean a rule has already run. An enabled proposed rule can schedule only after the save, with no historical catch-up. The normal save also nudges sync and may cause already configured Facts providers to run.

If a connection is interrupted, query status with the same ID. The proposal writer atomically exchanges the one edited file with a hidden staged file; the old live file at the hidden path is the publication witness. Recovery checks that witness, not merely whether the current config equals the candidate. If the exchange cannot be confirmed (for example, the marker is missing or its containing directory was replaced), the API returns `Unavailable` rather than saving a receipt or trying the write again. Proposal application requires atomic exchange support on the workspace filesystem. For a fragment edit, the state and fragment directories must be on the same filesystem. Ordinary Settings edits are unaffected.
