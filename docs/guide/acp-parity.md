# ACP workflow parity baseline

This is a comparison of everyday coding workflows, not a promise of keyboard,
pixel, or native-TUI parity. It is a checklist for attended Build/Code sessions,
not a claim that either provider has passed a live acceptance run. The Corral
column describes the intended state after this change set, subject to verification.

## Method and status

Compare the same disposable repository and fixture in the native TUI and in a
separate Corral-managed checkout. Inventory native command menus, skills,
options and permission flows; compare clarification, attachments, follow-up,
plan, diff, usage, history and restart. Check both what the native executable
registers and what it actually advertises over ACP: one does not imply the other.
Keep only sanitized shapes, counts and outcomes; never retain credentials, real
prompts or transcripts. Reproducible protocol shapes belong in
[scripted-peer.py](../../tools/acp-pilot/scripted-peer.py) or
[session.test.ts](../../packages/corral-pi/src/acp/session.test.ts), not in this
inventory.

Use these statuses for a particular provider/version and workflow:

- **works**: observed end to end with the relevant evidence.
- **partial**: observed, but a material part or constraint remains.
- **missing in Corral**: observed natively, but no corresponding Corral workflow.
- **native-only on this version**: available natively, with no confirmed ACP route
  in the tested version; do not generalize to other versions.
- **unverified: confirm first**: not demonstrated in the relevant live run.

Below, every Corral result is **unverified: confirm first** and every evidence
date is **not run**. Native/ACP entries are read-only source-audit facts or
comparison targets, not live observations. A dash in Blocker means no specific
blocker has been established, not that the workflow works. Shipped presets use
`opencode acp` and `agy acp --sandbox`; see
[example profiles](../../tools/acp-pilot/acp-profiles.toml). Historical probes
used OpenCode 2.3.2 and agy 1.5.19; they are not evidence for a current run.

## OpenCode

| Owner workflow | Native command/workflow | Observed ACP event/request/option | Corral result | Blocker | Evidence date |
|---|---|---|---|---|---|
| Discover commands/skills | Inventory command and skill menus | Source builds `available_commands_update`; native registration does not prove advertisement | unverified: confirm first — harness command catalog in composer | Provider must advertise commands | not run |
| Change settings/model | Inspect native settings/model picker | Inspect advertised options | unverified: confirm first — advertised ACP settings/model | Only advertised options; verify negotiation | not run |
| Give file context | Attach or select file in native UI | Inspect prompt content | unverified: confirm first — up to 4 uploads, 64 KiB aggregate text, fenced in prompt text | Not native resource links | not run |
| Guide next turn (follow-up/queue/steer) | Compare follow-up and steering | Initialize returns vendor steering hint | unverified: confirm first — Queue primary when busy | Vendor steering is not implemented | not run |
| Approve an action | Trigger a safe permission request | Inspect permission request/options | unverified: confirm first — separate permission card, one request at a time | No standing grants; unsafe/ambiguous requests deny-only | not run |
| Answer a question | Ask for clarification | Inspect `elicitation/create` if offered | unverified: confirm first — question separate from permissions | Only verified form subset supported | not run |
| Review diff/changes | Inspect native diff | Inspect tool/diff stream | unverified: confirm first — Git checkout Changes | Checkout changes, not agent-attributed | not run |
| Plan | Inspect native plan | Inspect plan updates | unverified: confirm first — harness plan | Provider must report plan | not run |
| Context/usage | Inspect native context/usage | Source builds `usage_update` with used, size and optional cost | unverified: confirm first — context used/size | Not billable usage; unknown stays unknown | not run |
| Title | Inspect session title | Inspect title update | unverified: confirm first — harness title | Provider must report title | not run |
| Find earlier work | `/timeline` jumps to message | Inspect history/update availability | unverified: confirm first — find in loaded messages and copy handoff | Not native timeline | not run |
| Continue after host loss/restart | Inspect native recovery | Initialize returns session capabilities; inspect loading support | unverified: confirm first — reconnect to living host; retained transcript and New Build in separate worktree after loss | No `session/load` resume or automatic takeover | not run |
| Sign-in/provider setup | Native account/provider setup | Inspect setup requirements | unverified: confirm first — owner sets up provider outside Corral | No account login flow | not run |
| MCP/plugins | Inspect native configuration | Initialize returns embeddedContext; inspect capabilities | unverified: confirm first — native setup remains external | No injected MCP servers or plugin setup | not run |
| Shell | Native shell workflow | Inspect requests | unverified: confirm first — permission cards for supported requests | No arbitrary client shell, terminal or filesystem | not run |
| Fork/undo/redo/rewind/export | Source registers fork, undo, redo, export and compact; inspect rewind | Inspect advertised commands | unverified: confirm first — copy handoff only | No fork/undo/redo/rewind/export; native registration is not ACP advertisement | not run |

## agy

| Owner workflow | Native command/workflow | Observed ACP event/request/option | Corral result | Blocker | Evidence date |
|---|---|---|---|---|---|
| Discover commands/skills | Source has agents and skills command modules | Inspect `available_commands_update` | unverified: confirm first — harness command catalog in composer | Provider must advertise commands | not run |
| Change settings/model | Inspect native settings/model picker | Inspect advertised options | unverified: confirm first — advertised ACP settings/model | Only advertised options; verify negotiation | not run |
| Give file context | Attach or select file in native UI | Inspect prompt content | unverified: confirm first — up to 4 uploads, 64 KiB aggregate text, fenced in prompt text | Not native resource links | not run |
| Guide next turn (follow-up/queue/steer) | Compare follow-up and steering | Inspect update and request shapes | unverified: confirm first — Queue primary when busy | Vendor steering is not implemented | not run |
| Approve an action | Source has permissions command module | Inspect execute permission request | unverified: confirm first — separate permission card, one request at a time | agy 1.5.19 ordinary execute requests without cwd are deny-only except one narrowly checked literal read; replacement blocker | not run |
| Answer a question | Ask for clarification | Source has `elicitation/create` request/fallback diagnostic | unverified: confirm first — question separate from permissions | Only verified form subset supported | not run |
| Review diff/changes | Source has diff command module | Inspect tool/diff stream | unverified: confirm first — Git checkout Changes | Checkout changes, not agent-attributed | not run |
| Plan | Inspect native plan | Inspect plan updates | unverified: confirm first — harness plan | Provider must report plan | not run |
| Context/usage | Source has context and usage command modules | Inspect usage updates | unverified: confirm first — context used/size | Not billable usage; unknown stays unknown | not run |
| Title | Inspect session title | Source has session-title update diagnostic | unverified: confirm first — harness title | Provider must report title | not run |
| Find earlier work | Source has search command module | Inspect history/update availability | unverified: confirm first — find in loaded messages and copy handoff | Search covers loaded messages | not run |
| Continue after host loss/restart | Source has load command module | Inspect loading support | unverified: confirm first — reconnect to living host; retained transcript and New Build in separate worktree after loss | No `session/load` resume or automatic takeover | not run |
| Sign-in/provider setup | Native account/provider setup | Inspect setup requirements | unverified: confirm first — owner sets up provider outside Corral | No account login flow | not run |
| MCP/plugins | Source has MCP command module | Inspect configuration/capabilities | unverified: confirm first — native setup remains external | No injected MCP servers or plugin setup | not run |
| Shell | Inspect native shell workflow | Inspect requests | unverified: confirm first — permission cards for supported requests | No arbitrary client shell, terminal or filesystem | not run |
| Fork/undo/redo/rewind/export | Source has fork and rewind command modules; inspect others | Inspect advertised commands | unverified: confirm first — copy handoff only | No fork/undo/redo/rewind/export | not run |

## Known limits

- **Checkout changes are read by pathname.** Untracked files are read component by
  component from the held checkout descriptor without following symlinks, and the
  checkout, Git directory and common directory identities are checked before and
  after every read. For an untracked read, the host also checks that the opened
  directories and file are still in place before returning data. This can miss a
  directory moved out and back entirely within that read; the held descriptors
  still read the same inodes. For tracked diffs, Git resolves the checkout path
  itself, so an agent that swaps the whole checkout out and back between the
  identity checks could briefly have another directory's diff shown. The agent
  already has the owner's filesystem authority; the risk is a mislabeled diff,
  not new access.

## How to record a live acceptance run

On Linux, use trusted installed candidate binaries and a trusted provider, with
absolute paths and a preauthenticated **disposable** account. The provider can
use its native HOME/XDG and incur network charges; this is not a security sandbox.
Do not use an owner workspace or CI. Set `P` to `agy` or `opencode`, and set
`CLI`, `DAEMON`, `HOST` and `PROVIDER_BIN` to their absolute executable paths:

```sh
python3 tools/acp-pilot/live-interactive.py "$P" --allow-live-provider --corral-next "$CLI" --corrald-next "$DAEMON" --corral-pi "$HOST" "--$P" "$PROVIDER_BIN"
```

The script exercises enrolled app-owner RPC, **not app rendering or paired-client
acceptance**. Record its redacted stage receipts and separately exercise the actual
UI and native TUI. For a coding journey, start from the same failing fixture test:
ask the agent to diagnose and fix it, run the test, and explain the patch. Independently
verify the resulting file bytes and passing test rather than trusting the agent's
report. Record date, provider/version, sanitized shapes/counts, status and blockers
per row; leave anything not exercised unverified. Never publish prompts, raw
transcripts or credentials.
