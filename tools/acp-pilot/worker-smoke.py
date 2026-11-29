#!/usr/bin/env python3
"""Opt-in Linux M6 smoke: real task dispatch, scripted ACP worker, real gate receipts."""

import argparse
import ctypes
from importlib.util import module_from_spec, spec_from_file_location
import json
from pathlib import Path
import re
import secrets
import shlex
import signal
import subprocess
import sys
import tempfile
import time


# Reuse the existing fixture's empty environment, private app client framing,
# absolute-binary validation, and owned-descendant cleanup. Never write .pyc
# into the candidate source tree, even without python3 -B.
sys.dont_write_bytecode = True
spec = spec_from_file_location("interactive_smoke", Path(__file__).with_name("interactive-smoke.py"))
smoke = module_from_spec(spec)
spec.loader.exec_module(smoke)
check, command, TIMEOUT = smoke.check, smoke.command, smoke.TIMEOUT

TASK, RUN = "T-001", "R1"
SESSION = f"{TASK}_{RUN}"
PROFILE, MODE = "smoke-worker", "smoke-edit"
BAD_SOURCE = "def unique(items):\n    return sorted(items) or None\n"


def gate_commands(marker):
    cases = (
        "assert unique(['z', 'a', 'z', 'b']) == ['z', 'a', 'b']",
        "assert unique([2, 1, 2]) == [2, 1]",
        f"assert unique([]) == []; assert open('dedupe.py').readline().strip() == '# {marker}'",
    )
    return [shlex.join([sys.executable, "-IB", "-c",
                       f"import runpy; unique = runpy.run_path('dedupe.py')['unique']; {case}; print('fixture-gate-{i}')"])
            for i, case in enumerate(cases, 1)]


def run_fixture_command(line, cwd, env):
    return subprocess.run(["/bin/sh", "-c", line], cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                          capture_output=True, timeout=5, check=False)


def configure(root, args, marker):
    board, repo, env, endpoint = smoke.prepare(root, args)
    (repo / "dedupe.py").write_text(BAD_SOURCE, encoding="utf-8")
    command(["git", "add", "--", "dedupe.py"], repo, env, "git add broken fixture")
    command(["git", "commit", "-m", "Seed broken worker fixture"], repo, env, "git commit broken fixture")
    base = command(["git", "rev-parse", "HEAD"], repo, env, "fixture base SHA").strip()
    gates = gate_commands(marker)
    for i, line in enumerate(gates, 1):
        result = run_fixture_command(line, repo, env)
        check(result.returncode == 1 and b"AssertionError" in result.stderr,
              f"broken fixture did not fail check {i} as expected")
    peer = Path(__file__).resolve().with_name("worker-peer.py")
    argv = json.dumps([sys.executable, "-I", str(peer), str(board), str(args.corral_next)], ensure_ascii=False)
    (board / ".corral-next" / "corral.toml").write_text(
        '# Disposable worker fixture; legacy route is an inert tripwire.\n'
        '[runner]\nmode = "process"\n'
        '[defaults]\nbase = "trunk"\nprofile = "smoke-inert"\nauto_dispatch = false\nauto_land = false\n'
        f'[projects.fixture]\npath = "repo"\ngate = {json.dumps(gates, ensure_ascii=False)}\n'
        f'[harnesses.worker-peer]\nacp_argv = {argv}\n'
        f'[profiles.{PROFILE}]\nharness = "worker-peer"\nacp_mode = "ask"\n'
        '[harnesses.worker-inert]\ncommand = "/usr/bin/false"\n'
        '[profiles.smoke-inert]\nharness = "worker-inert"\n', encoding="utf-8")
    return board, repo, env, endpoint, base, gates


def wait_for(read, label):
    deadline = time.monotonic() + TIMEOUT
    while time.monotonic() < deadline:
        result = read()
        if result is not None:
            return result
        time.sleep(0.10)
    raise smoke.SmokeError(f"{label}: deadline exceeded")


def file_and_dispatch(root, args, board, repo, env, marker, cli):
    body = root / "task.md"
    criteria = (
        "## Acceptance criteria\n"
        "- Keep the first occurrence of repeated strings in encounter order.\n"
        "- Keep the first occurrence of repeated integers in encounter order.\n"
        "- Return an empty list for empty input.\n"
        f"- Record marker {marker} in a Python comment.\n"
    )
    body.write_text(f"Fix `dedupe.unique` in `dedupe.py`; change no other file.\n\n{criteria}", encoding="utf-8")
    reference = root / "worker-reference.txt"
    reference.write_text("Fixture reference; not needed for the edit.\n", encoding="utf-8")
    filed = cli("new", "Preserve encounter order in unique", "--project", "fixture", "--ready",
                "--body-file", body, "--attach", reference)
    check(filed["task"]["id"] == TASK and filed["task"]["status"] == "ready"
          and filed["attachments"] == [f"{TASK}:1"], "unexpected newly filed fixture task or reference")
    bad = subprocess.run([args.corral_next, "--root", board, "dispatch", TASK,
                          "--profile", "smoke-inert", "--acp-mode", MODE], cwd=board, env=env,
                         stdin=subprocess.DEVNULL, capture_output=True, timeout=TIMEOUT, check=False)
    check(bad.returncode == 2 and b"ACP" in bad.stderr, "legacy profile did not refuse ACP mode")
    cwd = repo / ".worktrees" / TASK
    unlaunched = cli("show", TASK)
    check(unlaunched["task"]["status"] == "ready" and not unlaunched["runs"] and not cwd.exists(),
          "rejected legacy route changed the task, run, or checkout")
    dispatched = cli("dispatch", TASK, "--profile", PROFILE, "--acp-mode", MODE)
    run = dispatched["run"]
    check(dispatched["task"]["status"] == "running" and run["task"] == TASK and run["id"] == RUN
          and run["role"] == "worker" and run["profile"] == PROFILE and run["harness"] == "worker-peer"
          and "acp" in run["session"] and "process" in run["session"]["acp"]["inner"]
          and Path(run["worktree"]).resolve(strict=True) == cwd,
          "dispatch did not commit the one expected ACP worker")
    return criteria, cwd


def assert_completed_without_submission(owner, cli, marker, criteria):
    def finished():
        page = smoke.transcript(owner, "worker", SESSION)
        check(page["host"] == "running", "worker host was lost before the initial turn completed")
        messages = page["messages"]
        if page["replyable"] and any(m.get("stop_reason") == "end_turn" for m in messages):
            return messages
        return None

    messages = wait_for(finished, "initial worker turn")
    inputs = [m for m in messages if m["author"] == "user"]
    check(len(inputs) == 1 and inputs[0]["id"] == f"{SESSION}/input/initial:{RUN}"
          and any(item["kind"] == "text" and criteria.strip() in item["text"] for item in inputs[0]["items"]),
          "one durable initial input with full criteria was not retained")
    check(any({"kind": "text", "text": f"Edited candidate: {marker}"} in m["items"]
              for m in messages if m["author"] == "assistant"), "missing scripted edit acknowledgement")
    view = cli("show", TASK)
    check(view["task"]["status"] == "running" and len(view["runs"]) == 1
          and view["runs"][0]["head_sha"] is None and not view["checks"]
          and not any(e["kind"] in ("done", "gate", "landed") for e in cli("log", TASK)),
          "file edit, report, or end_turn submitted the task implicitly")
    reports = [a for a in view["artifacts"] if a["kind"] == "report"]
    check(len(reports) == 1 and reports[0]["by"] == "agent" and reports[0]["task"] == TASK
          and reports[0]["title"] == "Worker report", "worker report missing from task catalog")
    ref = f"{TASK}:{reports[0]['id']}"
    # The attachment event, not the task-level list row, records the run binding.
    receipts = [e for e in cli("log", TASK) if e["kind"] == "artifact" and e["detail"].get("reference") == ref]
    check(len(receipts) == 1 and receipts[0]["actor"] == "agent" and receipts[0]["run"] == RUN
          and receipts[0]["task"] == TASK and receipts[0]["detail"]["sha256"] == reports[0]["sha256"],
          "engine did not attribute the report to the bound worker")
    return ref


def submit_and_verify(owner, cli, artifact, repo, cwd, env, base, gates, marker, got_report):
    check(artifact(got_report) == f"Preserved first occurrence order. Fixture marker: {marker}\n",
          "stored report bytes did not match the freshly prompted marker")
    for i, line in enumerate(gates, 1):
        step = run_fixture_command(line, cwd, env)
        check(step.returncode == 0 and step.stdout == f"fixture-gate-{i}\n".encode(),
              f"independent post-edit check {i} failed before submission")
    head = command(["git", "rev-parse", "HEAD"], cwd, env, "candidate SHA").strip()
    changed = command(["git", "diff", "--name-only", base, head, "--"], cwd, env, "candidate paths")
    check(re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", head) and head != base and changed.splitlines() == ["dedupe.py"]
          and not command(["git", "status", "--porcelain"], cwd, env, "clean candidate"),
          "worker did not commit a clean candidate changing only dedupe.py")
    cmd_id = f"submit-{marker}"
    sent = owner.rpc("session.send", {"id": SESSION, "cmd_id": cmd_id, "text": f"Submit {marker}",
                                      "policy": "steer"})
    check(sent["session"] == SESSION and sent["entry"] == f"{SESSION}/input/{cmd_id}"
          and sent["disposition"] == "started" and sent.get("turn", 0) > 0,
          "owner continuation was not acknowledged as started")

    def ready():
        events = cli("log", TASK)
        if any(e["kind"] == "ready" and e["run"] == RUN for e in events):
            return events
        check(not any(e["kind"] in ("error", "blocked", "sent_back", "landed") for e in events),
              "explicit submission or gate failed, or candidate landed unexpectedly")
        return None

    events = wait_for(ready, "engine submission and gate")
    submissions = [e for e in events if e["kind"] == "done"]
    gates_logged = [e for e in events if e["kind"] == "gate"]
    check(len(submissions) == len(gates_logged) == 1 and not any(e["kind"] == "landed" for e in events),
          "expected exactly one explicit submission and gate, with no landing")
    submission, gate = submissions[0], gates_logged[0]
    check(submission["run"] == RUN and submission["actor"] == "agent"
          and submission["detail"]["sha"] == head and submission["detail"]["base_sha"] == base
          and submission["detail"]["summary"] == f"Explicit worker submission: {marker}",
          "engine submission receipt did not match the bound worker and candidate")
    view = cli("show", TASK)
    check(view["task"]["status"] == "review" and len(view["runs"]) == 1
          and view["runs"][0]["head_sha"] == head, "engine did not retain the submitted candidate in Review")
    checks = view["checks"]
    check(len(checks) == 1 and checks[0]["kind"] == "gate" and checks[0]["key"] == head
          and checks[0]["result"] == "pass" and checks[0]["run"] == RUN
          and checks[0]["round"] == view["task"]["round"] and gate["seq"] > submission["seq"]
          and gate["run"] == RUN and gate["detail"]["key"] == head and gate["detail"]["result"] == "pass"
          and gate["detail"]["log"] == checks[0]["log"] and gate["detail"].get("attempt_id"),
          "engine gate receipt was not a passing attempt on the exact submitted SHA")
    lines = artifact(checks[0]["log"]).splitlines()
    check([line for line in lines if line.startswith("fixture-gate-")] ==
          ["fixture-gate-1", "fixture-gate-2", "fixture-gate-3"], "engine gate log is missing three check results")
    check(command(["git", "rev-parse", "refs/heads/trunk"], repo, env, "unmodified fixture trunk").strip() == base,
          "fixture trunk changed without approval")


def run(root, args):
    daemon = None
    completed = False
    try:
        marker = f"worker-{secrets.token_hex(12)}"
        board, repo, env, endpoint, base, gates = configure(root, args, marker)

        def cli(*argv):
            return json.loads(command([args.corral_next, "--root", board, "--json", *argv],
                                      board, env, f"corral-next {argv[0]}"))

        def artifact(ref):
            check(isinstance(ref, str) and re.fullmatch(rf"{TASK}:[1-9][0-9]*", ref), "invalid fixture artifact ref")
            return command([args.corral_next, "--root", board, "artifact", "show", ref], board, env, "read artifact bytes")

        daemon = subprocess.Popen([args.corrald_next, "--root", board, "run"], cwd=board, env=env,
                                  stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                  stderr=subprocess.DEVNULL, start_new_session=True)
        smoke.wait_socket(endpoint, daemon)
        with smoke.Client(endpoint) as owner:
            owner.owner()
            criteria, cwd = file_and_dispatch(root, args, board, repo, env, marker, cli)
            report_ref = assert_completed_without_submission(owner, cli, marker, criteria)
            submit_and_verify(owner, cli, artifact, repo, cwd, env, base, gates, marker, report_ref)
            stopped = cli("stop", TASK)
            check(stopped["run"]["id"] == RUN and stopped["run"]["outcome"] == "stopped", "wrong worker stopped")
            owner.rpc("daemon.stop", {"drain": True})
        check(daemon.wait(timeout=TIMEOUT) == 0, "fixture daemon exited unsuccessfully")
        completed = True
    finally:
        if daemon is not None and daemon.poll() is None:
            daemon.terminate()
            try:
                daemon.wait(timeout=3)
            except subprocess.TimeoutExpired:
                daemon.kill()
                daemon.wait(timeout=3)
        forced = smoke.reap()
        check(not (completed and forced), "a descendant required signals after clean shutdown")


def main():
    parser = argparse.ArgumentParser(description=__doc__, epilog=
        "Pass trusted candidate executables (or an absolute Pi launcher with its runtime path). "
        "Runs only in disposable fixture HOME, board and checkout; no panes or providers.")
    for binary in ("corral-next", "corrald-next", "corral-pi"):
        parser.add_argument(f"--{binary}", required=True, type=smoke.executable)
    args = parser.parse_args()
    try:
        check(sys.platform == "linux" and smoke.CHILDREN.is_file(), "Linux with procfs child tracking is required")
        libc = ctypes.CDLL(None, use_errno=True)
        check(libc.prctl(smoke.PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) == 0, "could not enable Linux child subreaper")
        signal.signal(signal.SIGTERM, smoke.interrupted)
        with tempfile.TemporaryDirectory(prefix="acp-worker-", dir="/tmp") as scratch:
            run(Path(scratch).resolve(), args)
    except KeyboardInterrupt:
        print("FAIL: interrupted", file=sys.stderr)
        return 130
    except smoke.SmokeError as error:
        print(f"FAIL: {error}", file=sys.stderr)
        return 1
    except (*smoke.LOCAL_ERRORS, IndexError) as error:
        import traceback
        frame = traceback.extract_tb(error.__traceback__)[-1]
        print(f"FAIL: local I/O or malformed candidate response ({type(error).__name__} in {frame.name}:{frame.lineno})", file=sys.stderr)
        return 1
    print("PASS: ACP worker mode, one initial prompt, bound report, no implicit submission, explicit candidate and passing gate")
    return 0


if __name__ == "__main__":
    sys.exit(main())
