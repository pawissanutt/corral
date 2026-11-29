#!/usr/bin/env python3
"""Opt-in Linux M5 smoke: real app RPC/Corral/ACP host, one scripted peer per session."""

import argparse
import ctypes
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
CHILDREN = Path("/proc/thread-self/children")
PR_SET_CHILD_SUBREAPER = 36
LOCAL_ERRORS = (OSError, subprocess.TimeoutExpired, ValueError, KeyError, TypeError, AttributeError)


class SmokeError(Exception):
    pass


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
                size, = struct.unpack("<I", self.read(4, deadline))
                check(5 <= size <= CONTROL_MAX + 5, f"{method}: invalid control frame size")
                frame = self.read(size, deadline)
                check(frame[:5] == bytes(5), f"{method}: expected control on stream zero")
                reply = json.loads(frame[5:])
                check(reply.get("jsonrpc") == "2.0", f"{method}: expected JSON-RPC 2.0")
                if "id" not in reply and "method" in reply:
                    continue
                check(reply.get("id") == self.serial, f"{method}: mismatched RPC id")
                if "error" in reply:
                    # Never dump response messages/data, logs, or raw endpoint/auth material.
                    code = reply["error"].get("code")
                    code = code if isinstance(code, str) and re.fullmatch(r"[a-z_]{1,40}", code) else "unknown"
                    raise SmokeError(f"{method}: RPC refused ({code})")
                return reply["result"]
        except TimeoutError:
            pass
        raise SmokeError(f"{method}: RPC deadline exceeded")

    def owner(self, device=None):
        welcome = self.rpc("hello", {"proto": {"major": 1, "minor": 1},
                                     "client": {"kind": "cli", "version": "acp-smoke"},
                                     "caps": sorted(CAPS)}, timeout=5)
        check(CAPS.issubset(welcome["caps"]), "daemon did not negotiate required app capabilities")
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
    command(["git", "add", ".gitignore"], repo, env, "git add")
    command(["git", "commit", "-m", "Fixture base"], repo, env, "git commit")
    command([args.corral_next, "--root", board, "init", "--first-id", "1"], board, env, "board init")
    state = board / ".corral-next"
    (state / "corral.toml").write_text(
        '# Disposable ACP fixture.\n[runner]\nmode = "process"\n'
        '[defaults]\nbase = "trunk"\nauto_dispatch = false\nauto_land = false\n'
        '[projects.fixture]\npath = "repo"\n', encoding="utf-8")
    return board, repo, env, state / "daemon.sock"


def configure(owner):
    base = owner.rpc("config.get")
    peer = Path(__file__).resolve().with_name("scripted-peer.py")
    argv = json.dumps([sys.executable, "-I", str(peer)], ensure_ascii=False)
    draft = base["toml"] + f'\n[harnesses.smoke-peer]\nacp_argv = {argv}\n\n[profiles.{PROFILE}]\nharness = "smoke-peer"\n'
    saved = owner.rpc("config.put", {"toml": draft, "revision": base["revision"]})
    check(saved["toml"] == draft and saved["revision"] != base["revision"], "draft was not saved")
    check(owner.rpc("config.get") == saved, "saved ACP profile did not read back")


def transcript(owner, kind, session):
    reply = owner.rpc("detail.get", {"kind": "session", "id": session}, timeout=5)
    check(reply["body"]["kind"] == "session" and reply["next"] is None, "expected one transcript page")
    page = reply["body"]["body"]
    check(page["id"] == session and page["role"] == kind, f"{kind}: wrong transcript identity")
    return page


def turn(owner, kind, session, cwd, device):
    marker = f"{kind}-smoke-{secrets.token_hex(8)}"
    sent = owner.rpc("session.send", {"id": session, "cmd_id": marker, "text": marker, "policy": "steer"})
    entry = f"{session}/input/{marker}"
    check(sent["session"] == session and sent["entry"] == entry and sent["disposition"] == "started"
          and sent.get("turn", 0) > 0, f"{kind}: input was not acknowledged as started")
    expected = f"ACP-SMOKE-ACK {marker}\nprocess-cwd={cwd}\nsession-cwd={cwd}"
    deadline = time.monotonic() + TIMEOUT
    while time.monotonic() < deadline:
        page = transcript(owner, kind, session)
        check(page["host"] == "running" and page["replyable"], f"{kind}: host is not live and replyable")
        messages = page["messages"]
        if not any(m.get("stop_reason") == "end_turn" for m in messages):
            time.sleep(0.1)
            continue
        check(any(m["author"] == "user" and m["id"] == entry and m.get("input", {}).get("device") == device
                  and {"kind": "text", "text": marker} in m["items"] for m in messages),
              f"{kind}: no matching owner input in transcript")
        check(any(m["author"] == "assistant" and {"kind": "text", "text": expected} in m["items"]
                  for m in messages), f"{kind}: scripted ACK did not match marker and both cwd observations")
        return messages
    raise SmokeError(f"{kind}: no completed ACP turn before deadline")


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
            configure(owner)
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
    return 0


if __name__ == "__main__":
    sys.exit(main())
