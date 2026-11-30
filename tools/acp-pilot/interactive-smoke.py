#!/usr/bin/env python3
"""Opt-in Linux M5 smoke: real app RPC/Corral/ACP host, one scripted peer per session."""

import argparse
import base64
import ctypes
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import shlex
import signal
import socket
import stat
import struct
import subprocess
import sys
import tempfile
import time


TIMEOUT = 45
CONTROL_MAX = 60 * 1024
CAPS = {"device.v1", "settings.v1", "acp.settings.v1", "build.v1", "session.v1",
        "session.acp.v1", "session.state.v1", "session.transcript.v1"}
PROFILE = "smoke-profile"
WORKBENCH = "acp.workbench.v1"
WORKBENCH_PROFILE = "smoke-workbench"
SCRATCH_FILE = "scratch.txt"
CHILDREN = Path("/proc/thread-self/children")
PR_SET_CHILD_SUBREAPER = 36
LOCAL_ERRORS = (OSError, subprocess.TimeoutExpired, ValueError, KeyError, TypeError, AttributeError)


class SmokeError(Exception):
    pass


class RpcRefused(SmokeError):
    def __init__(self, method, code):
        self.code = code
        super().__init__(f"{method}: RPC refused ({code})")


def check(ok, message):
    if not ok:
        raise SmokeError(message)


def executable(value):
    path = Path(value)
    if not (path.is_absolute() and path.is_file() and os.access(path, os.X_OK)):
        raise argparse.ArgumentTypeError("pass an absolute executable path")
    return path


class Client:
    """The app-build-journey control framing over the private local app socket."""

    def __init__(self, endpoint):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.serial = 0
        try:
            self.sock.settimeout(2)
            self.sock.connect(str(endpoint))
        except BaseException:
            self.sock.close()
            raise

    def __enter__(self):
        return self

    def __exit__(self, *_exc):
        self.sock.close()

    def read(self, length, deadline):
        data = bytearray()
        while len(data) < length:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError
            self.sock.settimeout(remaining)
            chunk = self.sock.recv(length - len(data))
            check(chunk, "daemon closed the RPC connection")
            data.extend(chunk)
        return data

    def message(self, deadline, label):
        size, = struct.unpack("<I", self.read(4, deadline))
        check(5 <= size <= CONTROL_MAX + 5, f"{label}: invalid control frame size")
        frame = self.read(size, deadline)
        check(frame[:5] == bytes(5), f"{label}: expected control on stream zero")
        message = json.loads(frame[5:])
        check(message.get("jsonrpc") == "2.0", f"{label}: expected JSON-RPC 2.0")
        return message

    def rpc(self, method, params=None, timeout=TIMEOUT):
        self.serial += 1
        deadline = time.monotonic() + timeout
        payload = json.dumps({"jsonrpc": "2.0", "id": self.serial, "method": method,
                              "params": params if params is not None else {}}).encode()
        check(len(payload) <= CONTROL_MAX, "fixture RPC too large")
        self.sock.settimeout(timeout)
        try:
            self.sock.sendall(struct.pack("<I", len(payload) + 5) + bytes(5) + payload)
            while time.monotonic() < deadline:
                reply = self.message(deadline, method)
                if "id" not in reply and "method" in reply:
                    continue
                check(reply.get("id") == self.serial, f"{method}: mismatched RPC id")
                if "error" in reply:
                    # Never dump response messages/data, logs, or raw endpoint/auth material.
                    code = reply["error"].get("code")
                    code = code if isinstance(code, str) and re.fullmatch(r"[a-z_]{1,40}", code) else "unknown"
                    raise RpcRefused(method, code)
                return reply["result"]
        except TimeoutError:
            pass
        raise SmokeError(f"{method}: RPC deadline exceeded")

    def owner(self, device=None, *, workbench=False):
        caps = CAPS | {WORKBENCH} if workbench else CAPS
        welcome = self.rpc("hello", {"proto": {"major": 1, "minor": 1},
                                     "client": {"kind": "cli", "version": "acp-smoke"},
                                     "caps": sorted(caps)}, timeout=5)
        check(caps.issubset(welcome["caps"]), "daemon did not negotiate required app capabilities")
        check((WORKBENCH in welcome["caps"]) == workbench, "unexpected workbench capability negotiation")
        if device is None:
            device = self.rpc("device.enrol", {"name": "ACP Smoke", "app_version": "0"}, timeout=5)["id"]
        else:
            self.rpc("device.attach", {"device": device}, timeout=5)
        app = self.rpc("app.session", timeout=5)
        check(app["local"] is True and app["device"]["id"] == device, "expected an enrolled local owner")
        return device


def command(args, cwd, env, label):
    result = subprocess.run(args, cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                            capture_output=True, timeout=TIMEOUT, check=False)
    check(result.returncode == 0, f"{label} failed (exit {result.returncode})")
    return result.stdout.decode()


def prepare(root, args):
    board, bin_dir = root / "board", root / "bin"
    repo, home, runtime = board / "repo", root / "home", root / "run"
    xdg = {f"XDG_{name.upper()}_HOME": str(root / name) for name in ("config", "cache", "state", "data")}
    for directory in (board, repo, bin_dir, home, runtime, *(Path(p) for p in xdg.values())):
        directory.mkdir(mode=0o700)
    # Start from nothing: no provider tokens, board/runner overrides, Git config,
    # inherited app sockets, user PATH, or user configuration directories.
    env = {**xdg, "XDG_RUNTIME_DIR": str(runtime), "HOME": str(home), "TMPDIR": str(root),
           "PATH": f"{bin_dir}:/usr/bin:/bin", "LC_ALL": "C", "CORRAL_NEXT_BIN": str(args.corral_next),
           "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1",
           "GIT_CEILING_DIRECTORIES": str(root), "GIT_AUTHOR_NAME": "ACP Smoke",
           "GIT_AUTHOR_EMAIL": "fixture@example.invalid", "GIT_COMMITTER_NAME": "ACP Smoke",
           "GIT_COMMITTER_EMAIL": "fixture@example.invalid"}
    # This test refuses fallback to any real pane or default Pi/provider routes.
    for name, script in {
        "corral-pi": '[ "$1" = acp-host ] || exit 97\n' + f'exec {shlex.quote(str(args.corral_pi))} "$@"\n',
        "herdr": "exit 97\n",
    }.items():
        shim = bin_dir / name
        shim.write_text("#!/bin/sh\n" + script, encoding="utf-8")
        shim.chmod(0o700)
    command(["git", "init", "--template=", "-b", "trunk"], repo, env, "git init")
    (repo / ".gitignore").write_text("/.worktrees/\n", encoding="utf-8")
    tracked = [".gitignore"]
    if getattr(args, "workbench", False):
        (repo / SCRATCH_FILE).write_text("fixture base\n", encoding="utf-8")
        tracked.append(SCRATCH_FILE)
    command(["git", "add", *tracked], repo, env, "git add")
    command(["git", "commit", "-m", "Fixture base"], repo, env, "git commit")
    command([args.corral_next, "--root", board, "init", "--first-id", "1"], board, env, "board init")
    state = board / ".corral-next"
    (state / "corral.toml").write_text(
        '# Disposable ACP fixture.\n[runner]\nmode = "process"\n'
        '[defaults]\nbase = "trunk"\nauto_dispatch = false\nauto_land = false\n'
        '[projects.fixture]\npath = "repo"\n', encoding="utf-8")
    return board, repo, env, state / "daemon.sock"


def configure(owner, *, workbench=False):
    base = owner.rpc("config.get")
    peer = Path(__file__).resolve().with_name("scripted-peer.py")
    draft = base["toml"]
    profiles = [(PROFILE, "smoke-peer", [])]
    if workbench:
        profiles.append((WORKBENCH_PROFILE, "smoke-workbench-peer", ["--workbench"]))
    for profile, harness, extra in profiles:
        argv = json.dumps([sys.executable, "-I", str(peer), *extra], ensure_ascii=False)
        draft += f'\n[harnesses.{harness}]\nacp_argv = {argv}\n\n[profiles.{profile}]\nharness = "{harness}"\n'
    saved = owner.rpc("config.put", {"toml": draft, "revision": base["revision"]})
    check(saved["toml"] == draft and saved["revision"] != base["revision"], "draft was not saved")
    check(owner.rpc("config.get") == saved, "saved ACP profile did not read back")


def detail(owner, kind, session, **target):
    reply = owner.rpc("detail.get", {"kind": kind, "id": session, **target}, timeout=5)
    check(reply["body"]["kind"] == kind and reply["next"] is None, f"expected one {kind} page")
    return reply["body"]["body"]


def transcript(owner, kind, session):
    page = detail(owner, "session", session)
    check(page["id"] == session and page["role"] == kind, f"{kind}: wrong transcript identity")
    return page


def send(owner, session, cmd_id, text, **extra):
    sent = owner.rpc("session.send", {"id": session, "cmd_id": cmd_id, "text": text, "policy": "steer", **extra})
    check(sent["session"] == session and sent["entry"] == f"{session}/input/{cmd_id}"
          and sent["disposition"] == "started" and sent.get("turn", 0) > 0,
          "input was not acknowledged as started")
    return sent


def completed_messages(owner, kind, session):
    deadline = time.monotonic() + TIMEOUT
    while time.monotonic() < deadline:
        page = transcript(owner, kind, session)
        check(page["host"] == "running" and page["replyable"], f"{kind}: host is not live and replyable")
        messages = page["messages"]
        if any(m.get("stop_reason") == "end_turn" for m in messages):
            return messages
        time.sleep(0.1)
    raise SmokeError(f"{kind}: no completed ACP turn before deadline")


def turn(owner, kind, session, cwd, device):
    marker = f"{kind}-smoke-{secrets.token_hex(8)}"
    entry = send(owner, session, marker, marker)["entry"]
    messages = completed_messages(owner, kind, session)
    expected = f"ACP-SMOKE-ACK {marker}\nprocess-cwd={cwd}\nsession-cwd={cwd}"
    check(any(m["author"] == "user" and m["id"] == entry and m.get("input", {}).get("device") == device
              and {"kind": "text", "text": marker} in m["items"] for m in messages),
          f"{kind}: no matching owner input in transcript")
    check(any(m["author"] == "assistant" and {"kind": "text", "text": expected} in m["items"]
              for m in messages), f"{kind}: scripted ACK did not match marker and both cwd observations")
    return messages


def open_turn_state(owner, session, turn_no):
    request = {"topic": "session", "scope": session}
    owner.rpc("sub.open", request, timeout=5)
    deadline = time.monotonic() + TIMEOUT
    try:
        while time.monotonic() < deadline:
            message = owner.message(deadline, "live session state")
            if message.get("method") != "sub.delta":
                continue
            delta = message["params"]
            check(delta["topic"] == "session" and delta["scope"] == session, "wrong live session subject")
            state = delta.get("state")
            if state and state["turn"] == turn_no and state["open"]:
                return state
            owner.rpc("sub.ack", {**request, "cursor": delta["cursor"]}, timeout=5)
    except TimeoutError:
        pass
    raise SmokeError("workbench: no live state for the held turn before deadline")


def held_question(owner, session):
    deadline = time.monotonic() + TIMEOUT
    while time.monotonic() < deadline:
        cards = detail(owner, "session_cards", session).get("cards", [])
        if cards:
            check(len(cards) == 1 and cards[0]["kind"] == "question" and cards[0]["id"].startswith("acp-question:"),
                  "workbench: expected one ACP Question card")
            return cards[0]
        time.sleep(0.1)
    raise SmokeError("workbench: no held Question card before deadline")


def workbench_turn(owner, endpoint, device, session, cwd):
    commands = detail(owner, "session_commands", session).get("commands", [])
    check(any(c["name"] == "explain" and c["source"] == "host" for c in commands),
          "workbench: missing host command explain")
    marker = f"workbench-note-{secrets.token_hex(16)}"
    data = marker.encode()
    upload, sha = secrets.token_hex(16), hashlib.sha256(data).hexdigest()
    owner.rpc("attachment.begin", {"upload": upload, "kind": "file", "name": "note.txt", "media_type": "text/plain",
                                  "bytes": len(data), "sha256": sha})
    ack = owner.rpc("attachment.put", {"upload": upload, "offset": 0, "data": base64.b64encode(data).decode()})
    check(ack["ready"] and ack["received"] == len(data), "workbench: note.txt upload did not complete")
    command_text = "/explain foo"
    sent = send(owner, session, f"workbench-{secrets.token_hex(8)}", command_text,
                attachments=[{"kind": "upload", "upload": upload, "sha256": sha}])
    card = held_question(owner, session)
    plan = detail(owner, "session_plan", session).get("plan")
    check(plan and len(plan.get("steps", [])) == 2, "workbench: expected a two-step harness plan")
    state = open_turn_state(owner, session, sent["turn"])
    observation = state.get("acp_observation", {})
    check((observation.get("context_used"), observation.get("context_size")) == (80, 100),
          "workbench: missing harness context observation 80/100")
    check(state["usage"].get("reported") is False and state["usage"]["tokens"] == 0,
          "workbench: harness context was reported as billable usage")
    check(any(c["id"] == card["id"] and c["kind"] == "question" for c in state.get("cards", [])),
          "workbench: live state did not include the held Question card")

    # Read the same live, still-held turn before consuming the card on the opted-in connection.
    with Client(endpoint) as legacy:
        legacy.owner(device)
        older_state = open_turn_state(legacy, session, sent["turn"])
        check("acp_observation" not in older_state and not older_state.get("cards"),
              "workbench: live observation or card leaked to a client without opt-in")
        check(not detail(legacy, "session_cards", session).get("cards"),
              "workbench: Question detail leaked to a client without opt-in")
        try:
            detail(legacy, "session_commands", session)
        except RpcRefused as error:
            check(error.code == "refused", "workbench: expected capability refusal for legacy SessionCommands")
        else:
            raise SmokeError("workbench: SessionCommands served to a client without opt-in")

    options = [o["id"] for q in card["questions"] for o in q["options"] if o["label"] == "brief"]
    check(len(options) == 1, "workbench: expected the scripted brief choice")
    answer = {"id": session, "card": card["id"], "answers": [{"options": options}]}
    check(owner.rpc("session.card.answer", answer)["status"] == "answered", "workbench: answer was not accepted")
    try:
        repeated = owner.rpc("session.card.answer", answer)["status"]
    except RpcRefused as error:
        check(error.code == "conflict", "workbench: expected stale card conflict on repeat answer")
    else:
        check(repeated == "missing", "workbench: second answer did not report a missing card")

    messages = completed_messages(owner, "build", session)
    # The peer echoes only the bytes it actually received, before requesting the card answer.
    text = "".join(item["text"] for m in messages if m["author"] == "assistant"
                   for item in m["items"] if item["kind"] == "text")
    fence = f"attachment a1 sha256:{sha}"
    check(text.partition("\n")[0] == f"ACP-SMOKE-ACK {command_text}"
          and f"\n<{fence}>\n{marker}\n</{fence}>\n" in text and text.count(marker) == 1,
          "workbench: peer did not echo the exact command and one fenced note marker")

    # This edit is external to ACP; the peer never emits tools or diffs.
    with (cwd / SCRATCH_FILE).open("r+", encoding="utf-8") as scratch:
        scratch.seek(0, os.SEEK_END)
        scratch.write("changed outside the ACP turn\n")
    changes = detail(owner, "session_changes", session, comparison="session")
    check(Path(changes["root"]) == cwd and not changes.get("error")
          and any(f["path"] == SCRATCH_FILE and f["status"] == "M" for f in changes.get("files", [])),
          "workbench: SessionChanges did not list the tracked checkout edit")


def wait_socket(endpoint, daemon):
    deadline = time.monotonic() + TIMEOUT
    while time.monotonic() < deadline:
        check(daemon.poll() is None, "daemon exited before the private app socket was ready")
        try:
            info = endpoint.lstat()
            if stat.S_ISSOCK(info.st_mode) and stat.S_IMODE(info.st_mode) == 0o600 and info.st_uid == os.getuid():
                return
        except FileNotFoundError:
            pass
        time.sleep(0.05)
    raise SmokeError("private daemon socket not ready")


def reap():
    # The runner may detach a host before a start reply or failure is delivered.
    # Once daemon is reaped, a Linux child subreaper adopts any orphaned hosts and
    # peers. Only signal current direct children; no saved PID, session record,
    # process-group ID or pathname-derived ownership. A child's PID cannot be
    # reused before our waitpid (single-threaded, SIGCHLD default).
    start = time.monotonic()
    forced = False
    while True:
        try:
            if os.waitpid(-1, os.WNOHANG)[0]:
                continue
        except ChildProcessError:
            return forced
        elapsed = time.monotonic() - start
        check(elapsed < 10, "could not reap all fixture descendants")
        if elapsed >= 2:
            for pid in map(int, CHILDREN.read_text().split()):
                try:
                    os.kill(pid, signal.SIGKILL if elapsed >= 4 else signal.SIGTERM)
                    forced = True
                except ProcessLookupError:
                    pass
        time.sleep(0.05)


def run(root, args):
    daemon = device = active = None
    completed = False
    try:
        board, repo, env, endpoint = prepare(root, args)
        daemon = subprocess.Popen([args.corrald_next, "--root", board, "run"], cwd=board, env=env,
                                  stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                  stderr=subprocess.DEVNULL, start_new_session=True)
        wait_socket(endpoint, daemon)
        with Client(endpoint) as owner:
            device = owner.owner()
            configure(owner, workbench=args.workbench)
            sessions = {}
            for kind in ("build", "code"):
                params = {"project": "fixture", "name": f"acp-smoke-{kind}", "harness_profile": PROFILE}
                if kind == "build":
                    params["here"] = False
                row = owner.rpc(f"{kind}.start", params)
                active = row["id"]
                check(re.fullmatch(r"B-[a-z0-9]+", active) and all(active != session for session, _ in sessions.values()),
                      f"{kind}: expected a new Build/Code session ID")
                facts = row["build"]
                check(facts["harness"] == "acp" and row["profile"] == PROFILE and facts["mode"] == kind
                      and facts["project"] == "fixture" and facts["here"] == (kind == "code"),
                      f"{kind}: wrong profile or role facts")
                cwd = Path(facts["worktree"]).resolve(strict=True)
                check(Path(facts["repo_root"]).resolve(strict=True) == repo, f"{kind}: wrong repo")
                if kind == "build":
                    check(root in cwd.parents and cwd != repo and (cwd / ".git").is_file(),
                          "build: expected a separate fixture worktree")
                    worktrees = command(["git", "worktree", "list", "--porcelain"], repo, env, "git worktree list")
                    check(f"worktree {cwd}" in worktrees.splitlines(), "build: worktree not linked to project")
                else:
                    check(cwd == repo, "code: expected the existing project checkout")
                messages = turn(owner, kind, active, cwd, device)
                owner.rpc("session.terminate", {"id": active})
                sessions[kind] = (active, messages)
                active = None
        if args.workbench:
            with Client(endpoint) as owner:
                owner.owner(device, workbench=True)
                row = owner.rpc("build.start", {"project": "fixture", "name": "acp-smoke-workbench",
                                                "harness_profile": WORKBENCH_PROFILE, "here": False})
                active = row["id"]
                facts = row["build"]
                cwd = Path(facts["worktree"]).resolve(strict=True)
                check(row["profile"] == WORKBENCH_PROFILE and facts["harness"] == "acp" and facts["mode"] == "build"
                      and Path(facts["repo_root"]).resolve(strict=True) == repo and cwd.parent == repo / ".worktrees",
                      "workbench: expected attended ACP Build in a separate fixture checkout")
                workbench_turn(owner, endpoint, device, active, cwd)
                owner.rpc("session.terminate", {"id": active})
                active = None
        with Client(endpoint) as owner:
            owner.owner(device)
            for kind, (session, messages) in sessions.items():
                page = transcript(owner, kind, session)
                check(page["host"] == "not_running" and not page["replyable"] and page["messages"] == messages,
                      f"{kind}: retained transcript unavailable or changed after stop and reconnect")
            owner.rpc("daemon.stop", {"drain": True})
        check(daemon.wait(timeout=TIMEOUT) == 0, "daemon exited unsuccessfully")
        completed = True
    finally:
        try:
            if active and daemon is not None and daemon.poll() is None:
                try:
                    with Client(endpoint) as owner:
                        owner.owner(device)
                        owner.rpc("session.terminate", {"id": active}, timeout=6)
                except (SmokeError, *LOCAL_ERRORS):
                    pass  # Fall back to owned-process cleanup below.
        finally:
            if daemon is not None and daemon.poll() is None:
                daemon.terminate()
                try:
                    daemon.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    daemon.kill()
                    daemon.wait(timeout=3)
            forced = reap()
            check(not (completed and forced), "a descendant required signals after clean shutdown")


def interrupted(_sig, _frame):
    raise KeyboardInterrupt


def main():
    parser = argparse.ArgumentParser(description=__doc__, epilog=
        "Pass only trusted, already built candidate executables (or an absolute Pi launcher with its "
        "own runtime path). No automatic installation, owner board, panes or paid providers.")
    for binary in ("corral-next", "corrald-next", "corral-pi"):
        parser.add_argument(f"--{binary}", required=True, type=executable)
    parser.add_argument("--workbench", action="store_true", help="also exercise the scripted ACP workbench")
    args = parser.parse_args()
    try:
        check(sys.platform == "linux" and CHILDREN.is_file(), "Linux with procfs child tracking is required")
        libc = ctypes.CDLL(None, use_errno=True)
        check(libc.prctl(PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) == 0, "could not enable Linux child subreaper")
        signal.signal(signal.SIGTERM, interrupted)
        with tempfile.TemporaryDirectory(prefix="acp-smoke-", dir="/tmp") as scratch:
            run(Path(scratch).resolve(), args)
    except KeyboardInterrupt:
        print("FAIL: interrupted", file=sys.stderr)
        return 130
    except SmokeError as error:
        print(f"FAIL: {error}", file=sys.stderr)
        return 1
    except LOCAL_ERRORS as error:
        print(f"FAIL: local I/O or malformed candidate response ({type(error).__name__})", file=sys.stderr)
        return 1
    print("PASS: ACP Build and Code checkout, owner input and peer output, stop and retained transcript on reconnect")
    if args.workbench:
        print("PASS: ACP workbench command, text upload, one-shot question, plan, context, checkout changes and opt-in")
    return 0


if __name__ == "__main__":
    sys.exit(main())
