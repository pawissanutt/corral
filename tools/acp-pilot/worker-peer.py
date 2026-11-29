#!/usr/bin/env python3
"""Strict worker-only ACP stdio peer for worker-smoke.py; no provider or network."""

import json
import os
from pathlib import Path
import re
import shlex
import stat
import subprocess
import sys


SESSION = "scripted-acp-worker"
MODE = "smoke-edit"
TASK = "T-001"
RUN = "R1"


class PeerError(Exception):
    pass


def require(ok, reason):
    if not ok:
        raise PeerError(reason)


def write(**fields):
    print(json.dumps({"jsonrpc": "2.0", **fields}), flush=True)


def update(**fields):
    write(method="session/update", params={"sessionId": SESSION, "update": fields})


def command(*argv):
    result = subprocess.run(argv, stdin=subprocess.DEVNULL, capture_output=True,
                            timeout=20, check=False)
    require(result.returncode == 0, f"fixture worker command failed (exit {result.returncode})")
    return result.stdout


def check_binding(board, cli, negotiated_cwd):
    scratch = board.parent
    cwd = Path.cwd()
    require(scratch.parent == Path("/tmp") and scratch.name.startswith("acp-worker-")
            and stat.S_IMODE(scratch.stat().st_mode) == 0o700
            and scratch.stat().st_uid == os.getuid() and board == scratch / "board"
            and board.resolve(strict=True) == board, "not a private worker fixture")
    require(cli.is_absolute() and cli.is_file() and os.access(cli, os.X_OK), "invalid candidate CLI")
    require(os.environ.get("HOME") == str(scratch / "home")
            and os.environ.get("XDG_RUNTIME_DIR") == str(scratch / "run"), "inherited non-fixture HOME/runtime")
    expected = {"CORRAL_NEXT_ROOT": str(board), "CORRAL_TASK": TASK,
                "CORRAL_RUN": RUN, "CORRAL_ACTOR": "agent"}
    require({name: value for name, value in os.environ.items() if name.startswith("CORRAL_")} == expected,
            "incorrect trusted worker binding or leaked Corral environment")
    require(cwd == board / "repo" / ".worktrees" / TASK and negotiated_cwd == str(cwd)
            and (cwd / ".git").is_file(), "not the assigned worker checkout")
    # Check Git's own observations before any write, not just the ACP cwd string.
    git = "/usr/bin/git"
    require(command(git, "rev-parse", "--show-toplevel").decode().strip() == str(cwd)
            and command(git, "rev-parse", "--path-format=absolute", "--git-common-dir").decode().strip()
                == str(board / "repo" / ".git")
            and command(git, "symbolic-ref", "--short", "HEAD").decode().strip() == f"corral/{TASK}"
            and not command(git, "status", "--porcelain"), "unexpected Git worktree identity or state")


def first_turn(text, board, cli):
    # The random marker is read from this initial prompt, not argv or env.
    # The peer never reads the board, prompt file, or reference contents.
    marker = re.search(r"^- Record marker (worker-[a-f0-9]{24}) in a Python comment\.$", text, re.M)
    require(marker is not None and "## Acceptance criteria\n" in text and all(line in text.splitlines() for line in (
        "- Keep the first occurrence of repeated strings in encounter order.",
        "- Keep the first occurrence of repeated integers in encounter order.",
        "- Return an empty list for empty input.",
    )), "initial prompt omitted fixture acceptance criteria")
    require(f"Task: {TASK}\nRun: {RUN}\n" in text, "initial prompt omitted task/run binding metadata")
    require(f"{TASK}:1 (reference)" in text and "worker-reference.txt" in text,
            "initial prompt omitted reference metadata")
    require(any(shlex.split(line)[:3] == [str(cli), "done", TASK]
                for line in text.splitlines() if line.startswith("    ")),
            "initial prompt omitted the assigned CLI and task")
    marker = marker[1]
    file = Path("dedupe.py")
    require(not file.is_symlink() and file.read_text(encoding="utf-8") ==
            "def unique(items):\n    return sorted(items) or None\n", "wrong starting source")
    file.write_text(f"# {marker}\ndef unique(items):\n    return list(dict.fromkeys(items))\n", encoding="utf-8")
    # ACP submission admits an already committed clean candidate.
    command("/usr/bin/git", "add", "--", "dedupe.py")
    command("/usr/bin/git", "commit", "-m", "Preserve encounter order")
    report = board.parent / "worker-report.md"
    with report.open("x", encoding="utf-8") as out:
        out.write(f"Preserved first occurrence order. Fixture marker: {marker}\n")
    try:
        # No --root override: this exercises the trusted inherited binding.
        command(cli, "artifact", "add", TASK, report, "--kind", "report", "--title", "Worker report")
    finally:
        report.unlink()
    update(sessionUpdate="agent_message_chunk", content={"type": "text", "text": f"Edited candidate: {marker}"})
    return marker


def main(board, cli):
    state = "initialize"
    marker = None
    for raw in sys.stdin.buffer:
        request = json.loads(raw)
        method, params = request["method"], request["params"]
        if method == "session/cancel" and "id" not in request:
            continue  # Only idle turns are cancelled on cleanup in this fixture.
        if state == "initialize" and method == "initialize":
            require(params["protocolVersion"] == 1, "unexpected ACP protocol")
            result = {"protocolVersion": 1, "agentCapabilities": {"loadSession": False}}
            state = "session/new"
        elif state == "session/new" and method == "session/new":
            require(params["mcpServers"] == [], "fixture does not accept MCP servers")
            check_binding(board, cli, params["cwd"])
            result = {"sessionId": SESSION, "modes": {
                "currentModeId": "ask", "availableModes": [{"id": "ask"}, {"id": MODE}],
            }}
            state = "session/set_mode"
        elif state == "session/set_mode" and method == "session/set_mode":
            require(params == {"sessionId": SESSION, "modeId": MODE}, "dispatch mode override not applied")
            update(sessionUpdate="current_mode_update", currentModeId=MODE)
            result = {}
            state = "session/prompt"
        elif state == method == "session/prompt":
            require(params["sessionId"] == SESSION and all(p["type"] == "text" for p in params["prompt"]),
                    "unexpected worker input format")
            text = "".join(p["text"] for p in params["prompt"])
            if marker is None:
                marker = first_turn(text, board, cli)
                # Return end_turn first; driver verifies there was no submission
                # or gate before sending the owner's explicit continuation.
            else:
                require(text == f"Submit {marker}", "duplicate initial prompt or unexpected owner input")
                command(cli, "done", TASK, "--summary", f"Explicit worker submission: {marker}")
                state = "finished"
            result = {"stopReason": "end_turn"}
        else:
            raise PeerError("unexpected ACP request")
        write(id=request["id"], result=result)
    return 0


if __name__ == "__main__":
    try:
        require(sys.flags.isolated and len(sys.argv) == 3, "invoke only from worker-smoke.py")
        sys.exit(main(Path(sys.argv[1]), Path(sys.argv[2])))
    except PeerError as error:
        print(f"fixture peer failed: {error}", file=sys.stderr)
        sys.exit(1)
    except (OSError, ValueError, KeyError, TypeError, subprocess.TimeoutExpired) as error:
        print(f"fixture peer failed: {type(error).__name__}", file=sys.stderr)
        sys.exit(1)
