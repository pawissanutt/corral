#!/usr/bin/env python3
"""Deterministic private v2 host for daemon launch/routing tests; no provider."""
import datetime
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import time

assert len(sys.argv) == 6 and sys.argv[1:3] == ["acp-host", "--spec"] and sys.argv[4] == "--profile-file"
os.umask(0o077)
spec = json.loads(Path(sys.argv[3]).read_text())
checkout = spec["checkout"]
repo = Path(spec["cwd"])
dir = Path(spec["dir"])
sock = Path(spec["socket"])
role = spec["role"]
assert role in ("build", "code") and spec["interaction"] == "attended" and "binding" not in spec
profile_path = Path(sys.argv[5])
assert profile_path == dir / "profile.json" and profile_path.stat().st_mode & 0o777 == 0o600
profile = json.loads(profile_path.read_text())
assert profile["kind"] == "acp" and profile["name"] == spec["profile"]
assert not {"CORRAL_TASK", "CORRAL_RUN", "CORRAL_ACTOR"} & os.environ.keys()
assert spec["argv"][1:] == ["--secret-fixture-only"]
if spec["options"].get("mode") == "unsupported-mode-fixture":
    print("untrusted agent diagnostic: --secret-fixture-only", file=sys.stderr)
    print("corral-pi: ACP requested option not advertised", file=sys.stderr)
    sys.exit(2)


def persist(name, value):
    pending = dir / (name + ".tmp")
    pending.write_text(json.dumps(value))
    pending.replace(dir / name)


def git(*args):
    return subprocess.check_output(["git", "-C", repo, *args], text=True).strip()


sid = spec["sessionId"]
name = checkout.get("name", sid.lower())
base = git("rev-parse", "HEAD")
if checkout["here"]:
    branch, worktree = git("branch", "--show-current"), repo
else:
    branch, worktree = "build/" + name, repo / ".worktrees" / ("build-" + name)
    git("worktree", "add", "-b", branch, str(worktree), base)
now = datetime.datetime.now(datetime.timezone.utc).isoformat()
identity = dict(harness="acp", session_id=sid, role=role, profile=spec["profile"],
                pid=os.getpid(), cwd=str(worktree), socket=str(sock),
                instance_id=spec["instanceId"], generation=spec["instanceId"])
with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as server:
    server.bind(str(sock))
    os.chmod(sock, 0o600)
    server.listen()
    server.settimeout(0.25)
    persist("session.json", dict(version=1, id=sid, name=name, harness="acp",
            harnessProfile=spec["profile"], role=role, pid=os.getpid(), socket=str(sock),
            instanceId=spec["instanceId"], cwd=str(worktree), worktree=str(worktree),
            repoRoot=str(repo), repository=True, workspaceRoot=checkout["workspace"],
            project=checkout.get("project"), here=checkout["here"],
            trustedCode=role == "code", base=base, branch=branch, created=now, updated=now,
            profile=profile["name"], profile_digest=profile["digest"], profile_snapshot=profile))
    persist("observed-options.json", spec["options"])
    persist("acp-host.json", dict(identity, version=1, status="ready"))
    transcript = dir / "acp-transcript.jsonl"
    transcript.touch()
    counts = dict(live=0, waiting=0, total=0)
    usage = dict(tokens=0, context_tokens=0, context_window=0, cost_partial=True, reported=False)
    state = dict(mode="headless", turn=0, open=False, paused=False, acp=dict(
        requested=spec["options"], options=[]), can=[dict(id="send"), dict(id="stop")],
        usage=usage, queue_total=0, children=counts, jobs=counts)
    deadline = time.monotonic() + 12
    stopped = False
    while not stopped and time.monotonic() < deadline:
        try:
            conn, _ = server.accept()
        except TimeoutError:
            continue
        with conn, conn.makefile("rwb") as stream:
            conn.settimeout(1)
            verified = False
            for line in stream:
                req = json.loads(line)
                command, args = req["command"], req["args"]
                assert req["version"] == 2 and (verified or command == "hello")
                if command == "hello":
                    verified = True
                    result = dict(identity, protocol=2)
                elif command == "get_state":
                    result = state
                elif command in {"events_since", "live_since"}:
                    result = dict(last=0, next=0, events=[], more=False, state=state)
                elif command == "submit_input" and args.get("attachments"):
                    # The bytes must be in place when the host reads them.
                    store = dir / "runtime" / "attachments"
                    assert all((store / item["sha256"]).is_file() for item in args["attachments"])
                    result = dict(request_id=req["id"], input=args["input_id"], disposition="rejected",
                                  reason="This ACP agent does not accept image input")
                elif command == "submit_input":
                    with transcript.open("a") as output:
                        for mid, parent, message in [
                            ("owner", None, dict(role="user", content=args["text"],
                                corralRequestId=args["input_id"], corralInput=dict(origin="owner"))),
                            ("assistant", "owner", dict(role="assistant", content="fixture response")),
                        ]:
                            print(json.dumps(dict(type="message", id=mid, parentId=parent,
                                                 timestamp=now, message=message)), file=output)
                    state["turn"] = 1
                    result = dict(request_id=req["id"], input=args["input_id"],
                                  disposition="started", turn=1)
                elif command == "shutdown":
                    result, stopped = dict(shutting_down=True), True
                else:
                    raise AssertionError(command)
                stream.write((json.dumps(dict(version=2, id=req["id"], ok=True, result=result)) + "\n").encode())
                stream.flush()
                if stopped:
                    break
    sock.unlink()
    persist("acp-host.json", dict(identity, version=1, status="stopped" if stopped else "lost"))
