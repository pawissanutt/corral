# Owner Inbox

The Inbox records what someone explicitly brought to the owner's attention and keeps the
outcome after the live item is gone. Needs Me shows only what currently needs a decision;
Artifacts stores what work produced; Documents (T-2176) organizes what is worth keeping.

## Items

| Kind | Created by | Source action (`source`) | Leaves To review when |
|---|---|---|---|
| `handoff` | `corral inbox handoff` (agent or owner) | `handoff:<key>` | the owner acknowledges it |
| `question` | the engine, in the same transaction as a task's `blocked` event | `blocked:<event seq>` | the task leaves Blocked |

Nothing else creates items: completions, artifact attachments, logs and other events do not.

A question is the same required action Needs Me shows (the task's block). It is answered only
through the task's existing operations (Reply, Retry, Approve, …), which keep their own
authorization and concurrency checks. Reading an item never changes its outcome, and
acknowledging a question is refused with the task's next steps: dismissal cannot satisfy it.
A newer block on the same task supersedes the older item, so one block has at most one
open item.

Outcomes (`answered`, `resumed`, `retried`, `stopped`, `dropped`, `cleared`, `superseded`,
`acknowledged`) carry the resolving event's `seq`, the actor and time. An owner reply keeps
only a bounded excerpt of the owner's own text; attachment content, tool arguments and
approval payloads are never copied into the Inbox.

Chat and build session cards (ask_user in a chat, plan review, exit) live in their Pi host and
stay Needs Me only for now.

## Shared conventions (with Documents)

- **Project**: a configured project ID. Every handoff has one (given, or its task's).
- **Source action**: `<kind>:<id>` as above; a later document proposal uses
  `proposal:<key>` with the same idempotency rule.
- **Artifact references**: canonical `T-12:3` (or `<project>:<n>`), validated on creation and
  linked, never copied.
- **Item IDs**: `I-<n>`, stable for the item's life.

## Commands

```bash
corral inbox handoff "Routing audit ready" -p corral --task T-12 \
  --summary "Report and rollout findings" --artifact T-12:3 --key audit-1
corral inbox list [--history] [-p PROJECT] [WORDS...]
corral inbox read I-4 [--unread]
corral inbox ack I-4
```

A retried handoff with the same `--key` and content returns the first item; the same key
with different content is refused.
Agents may only hand off: reading and acknowledging are the owner's, and acknowledging leaves
the read state as it was. Search matches every word, case-insensitively, against the item's
shown text, its outcome and the owner's note.

## Wire

`inbox.v1`: `detail.get` with `{"kind":"inbox","history":false,"project":"corral","filter":"audit"}`
serves `InboxPage { rows }` (at most 200, paged). Project rows carry
`inbox: { open, unread }`, so any Inbox change moves the Projects topic. Changes go through
`op.submit` with `inbox_handoff`, `inbox_read` and `inbox_acknowledge`.
