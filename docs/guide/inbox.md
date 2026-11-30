# Owner Inbox

The Inbox records what someone explicitly brought to the owner's attention and keeps the
outcome after the live item is gone. Needs Me shows only what currently needs a decision;
Artifacts stores what work produced; Documents (T-2176) organizes what is worth keeping.

## Items

| Kind | Created by | Source action (`source`) | Leaves To review when |
|---|---|---|---|
| `handoff` | `corral inbox handoff` (agent or owner) | `handoff:<key>` | the owner acknowledges it |
| document placement proposal | `corral inbox propose` (agent or owner) | `proposal:<key>` | the owner accepts, redirects, or dismisses it |
| `question` | the engine, in the same transaction as a task's `blocked` event | `blocked:<event seq>` | the task leaves Blocked, or its card is answered |
| `question` | corrald, when a chat or build shows a question card (Needs Me's chat and build blockers) | `card:<session>/<card id>` | its card is answered, or the session moves on without it |

Nothing else creates items: completions, artifact attachments, logs and other events do not.
A placement proposal links an existing artifact; it does not itself change Documents.

A question is the same required action Needs Me shows. Reading an item never changes its
outcome, and acknowledging a question is refused with the task's next steps: dismissal cannot
satisfy it. A newer block on the same task supersedes the older item, so one block has at most
one open item.

How a question is answered depends on what holds it, and both surfaces use the same path:

- **A host's question card** (a worker's `ask_user` or tool approval, a chat's or build's
  question): the item names the card (`card: { session, id, approval }`, the session `T-12_R1`
  for a task's run). It is answered only on that card (`session.card.answer`), whose host
  refuses a stale or already answered card before anything happens. corrald records the outcome
  only when the host took this request's own answer (`accepted: true` on its reply, never for a
  status an earlier or concurrent answer left behind) and confirms or accepts it (`delivered`, `answered`, or `started` for an
  exit or plan it carries out), with the chosen option; a dismissal records nothing. A plan approval
  the host is still `preparing` is kept on the open item as that attempt (the host and epoch
  its reply names; a late reply for an earlier epoch never replaces a later one). Only the
  host's own `plan_status` for that exact card settles it: `started` at that epoch makes it the
  outcome; a failure at that epoch, or a closed and idle review that never reported a start,
  drops it and leaves the card to be answered again; an ended session's attempt its host can
  no longer report is stopped. The card leaving says nothing by itself.
  Attempts live in the store: after corrald restarts, its first passes ask about every one still
  open.
  An answer recorded before any pass saw its card is filed under its session's project
  and focus, as a pass would have filed it. A card answered before corrald saw it still gets one item, and one a newer block
  superseded first keeps the answer as its outcome; a card answered once is never answered
  again on another item. The confirmed
  answer to a task's card ends that task's block at once, whatever the next poll finds; a host
  that has not caught up yet does not ask the answered card again. An ordinary `Reply` to a task whose block a card holds is refused before anything is
  sent: text is neither consent to a tool call nor a structured answer.
- **Any other block** (a lost worker, a failed gate, a manual block): the task's own steps.
  The `Reply` a block offers carries `block: <event seq>` (`corral reply T-12 TEXT --block N`),
  and the engine refuses it before sending anything once that block is answered or replaced, so
  answering twice (two surfaces, a retry after reconnecting) or from a stale screen delivers one
  answer. A `Reply` without `block` stays an ordinary message to the worker.

Outcomes (`answered`, `resumed`, `retried`, `stopped`, `dropped`, `cleared`, `superseded`,
`acknowledged`) carry the resolving event's `seq` when one did, the actor and time. An owner
reply keeps only a bounded excerpt of the owner's own text; a card answer keeps the chosen
options and, except for an approval, the typed text.

Tool approvals keep their payload on the live card only. The Pi host reports an approval in its
state as `approval: true` with its kind only (`Tool approval (bash)`), and the engine and corrald
replace any approval's words with a fixed summary before they reach a block, an event, an item
or its search text. A question from a host that does not say `approval: false` (an older host)
is treated as an approval. Attachment content and tool arguments are never copied into the Inbox.

corrald brings chats' and builds' cards to the Inbox whenever it reads their rows for a client
that follows builds (the app does): every card a host holds is its own item, not only the one
its row shows. A host lists at most eight; from a full list corrald infers nothing about the
cards missing from it; otherwise a card the session no longer holds moves to History as
answered in the session (`resumed`). Ending a chat or build stops its open cards (`stopped`):
they were never answered. A build's list counts as complete only once its host was read, and a
chat's plan review cards reach the Inbox when answered. A host it cannot read leaves the items open rather than calling the cards
gone. A build's waiting card (a question, a plan review or its exit) becomes an item titled by
the build; its card title stays on the card, since corrald cannot tell an approval's from it.

A worker's block recorded before the Inbox existed is backfilled without the worker's words,
which may be an approval's command.

## Shared conventions (with Documents)

- **Project**: a configured project ID. Every handoff has one (given, or its task's).
- **Source action**: `<kind>:<id>` as above. Proposal keys are derived automatically from
  canonical proposal content; handoffs may supply their own key.
- **Artifact references**: canonical `T-12:3` (or `<project>:<n>`), validated on creation and
  linked, never copied.
- **Item IDs**: `I-<n>`, stable for the item's life.

## Commands

```bash
corral inbox handoff "Routing audit ready" -p corral --task T-12 \
  --summary "Report and rollout findings" --artifact T-12:3 --key audit-1
corral inbox propose "Refresh routing guide" -p corral --artifact T-12:3 \
  --reason "Includes the new routing findings" --document D-4 --revision 2
corral inbox propose "Routing audit" -p corral --artifact T-12:3 \
  --reason "Keep the audit available" --folder F-2 --new-folder Audits
corral inbox list [--history] [-p PROJECT] [WORDS...]
corral inbox read I-4 [--unread]
corral inbox ack I-4
```

A retried handoff with the same `--key` and content returns the first item; the same key
with different content is refused.
Agents may hand off and propose placements; reading, acknowledging, and proposal decisions are
the owner's. Acknowledging leaves the read state as it was. Search matches every word,
case-insensitively, against the item's shown text, its outcome and the owner's note.

Use `corral doc list PROJECT` to find folders, document IDs and their current revisions.
Prefer proposing an update to an existing document over making a new page when the existing
page is the right home. Give both `--document D-N` and its current `--revision N`; the title
is the suggestion's title, not a rename of the page. Otherwise propose a new page: omit
`--folder` for the project root, or provide `--folder F-N` for an existing folder. New folders
are explicit: `--new-folder NAME` proposes one under that folder, or under the root if no
folder is given. A page created from a proposal starts with type `document`. In Activity › Inbox,
the owner can open the exact source, accept the proposal, redirect it, or dismiss it. History
records the outcome and, if accepted or redirected, links to the resulting document revision.
That link stays pinned even when later revisions are published.

While the source still belongs to the project, retries with the same canonical proposal input
return the same item automatically; no `--key` is needed. An identical decision retry returns
the recorded result without publishing again.
If acceptance fails because the target is stale, the proposal stays open. Review the current
destination in Redirect and make a new decision (which can choose the same page at its new
revision), or dismiss the proposal.

## Wire

`inbox.v1`: `detail.get` with `{"kind":"inbox","history":false,"project":"corral","filter":"audit"}`
serves `InboxPage { rows }` (at most 200, paged). Project rows carry
`inbox: { open, unread }`, so any Inbox change moves the Projects topic. Changes go through
`op.submit` with `inbox_handoff`, `inbox_read`, `inbox_acknowledge`,
`inbox_propose_placement` and `inbox_decide_placement`.
