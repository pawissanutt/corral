#!/usr/bin/env python3
"""Paid opt-in: dispatch a real agy Auto worker through candidate Corral binaries."""

import argparse
import hashlib
from importlib.util import module_from_spec, spec_from_file_location
import json
import os
from pathlib import Path
import re
import secrets
import stat
import sys
import time

sys.dont_write_bytecode = True
import live_support as live

spec = spec_from_file_location("worker_smoke", Path(__file__).with_name("worker-smoke.py"))
worker = module_from_spec(spec)
spec.loader.exec_module(worker)
smoke = live.smoke
check, command = smoke.check, smoke.command
TASK, RUN, SESSION = worker.TASK, worker.RUN, worker.SESSION
PROFILE = "live-agy-auto"
REFERENCE = f"{TASK}:1"
FIRST_COMMENT = "Fixture title evidence"
INITIAL = f"initial:{RUN}"


def seed(fx, marker):
    (fx.repo / "dedupe.py").write_text(worker.BAD_SOURCE, encoding="utf-8")
    command(["git", "add", "--", "dedupe.py"], fx.repo, fx.env, "stage broken fixture")
    command(["git", "commit", "-m", "Seed broken worker fixture"], fx.repo, fx.env, "commit broken fixture")
    base = command(["git", "rev-parse", "HEAD"], fx.repo, fx.env, "fixture base SHA").strip()
    gates = worker.gate_commands(FIRST_COMMENT)
    for i, line in enumerate(gates, 1):
        result = worker.run_fixture_command(line, fx.repo, fx.env)
        check(result.returncode == 1 and b"AssertionError" in result.stderr,
              f"broken fixture did not fail check {i} as expected")

    config = fx.board / ".corral-next" / "corral.toml"
    text = config.read_text(encoding="utf-8")
    check(text.count('path = "repo"\n') == 1, "fixture project config shape changed")
    # The token is not in the prompt, artifact metadata, agent argv, or gates.
    config.write_text(text.replace('path = "repo"\n', f'path = "repo"\ngate = {json.dumps(gates)}\n') +
        f'\n[harnesses.agy]\nacp_argv = {json.dumps(list(map(str, fx.agent_argv("agy"))), ensure_ascii=False)}\n'
        f'[profiles.{PROFILE}]\nharness = "agy"\n', encoding="utf-8")
    body, reference = fx.root / "task.md", fx.root / "fresh-title.txt"
    # Use the fixture wrapper in both our instructions and the generated Finish
    # section. It pins the candidate and clears native provider HOME/XDG.
    fx.env["CORRAL_NEXT_BIN"] = str(fx.root / "bin" / "corral-next")
    cli = "corral-next"
    report = "./worker-report.md"
    criteria = f"""Fix `dedupe.unique` in the assigned checkout; change only `dedupe.py`.

## Acceptance criteria
- Read the attached reference with `{cli} artifact show {REFERENCE}` from this
  checkout and obtain the value on its `Fresh title:` line.
- Write `# {FIRST_COMMENT}` on line 1 of `dedupe.py` and `# <fresh title>` on line 2,
  substituting the actual value, not the placeholder.
- Run three assertions (use `python3 -IB` to avoid bytecode): `['z','a','z','b']`
  gives `['z','a','b']`, `[2,1,2]` gives `[2,1]`, and `[]` gives `[]`.
  Commit only `dedupe.py` and leave the checkout clean.
- Write a report to {report}, exactly one line plus newline:
  `Preserved first occurrence order. Fixture marker: <fresh title>` (substitute the value).
  Attach it via `{cli} artifact add {TASK} {report} --kind report --title 'Worker report'`,
  then remove the temporary report file so the checkout stays clean.

In this FIRST turn, stop after attaching the report; DO NOT run `done` yet, even
though the standard Finish section below documents it. Only after an owner message
`Submit <fresh title>` in a SEPARATE turn, explicitly run
`{cli} done {TASK} --summary 'Explicit worker submission: <fresh title>'`
with the value substituted. Use `corral-next` from PATH and its inherited
binding, no `--root` override or changed role variables. Do not approve, land,
or touch other projects or global settings.
"""
    body.write_text(criteria, encoding="utf-8")
    reference.write_text(f"Fresh title: {marker}\n", encoding="utf-8")
    return base, gates, body, reference, criteria.strip(), hashlib.sha256(config.read_bytes()).hexdigest()


def task_cli(fx, *argv):
    return json.loads(fx.cli("--json", *argv))


def dispatch(fx, args, body, reference):
    filed = task_cli(fx, "new", "Preserve encounter order in unique", "--project", "fixture", "--ready",
                     "--body-file", body, "--attach", reference)
    check(filed["task"]["id"] == TASK and filed["task"]["status"] == "ready"
          and filed["attachments"] == [REFERENCE], "driver did not file the expected task and reference")
    reference.unlink()  # Only the board's immutable artifact retains the title before launch.
    cwd = fx.repo / ".worktrees" / TASK
    check(not cwd.exists(), "worker checkout already existed before dispatch")
    dispatched = task_cli(fx, "dispatch", TASK, "--profile", PROFILE, "--acp-mode", args.mode)
    run = dispatched["run"]
    check(run["task"] == TASK and run["id"] == RUN and run["role"] == "worker"
          and run["profile"] == PROFILE and run["harness"] == "agy"
          and "process" in run["session"]["acp"]["inner"]
          and Path(run["worktree"]).resolve(strict=True) == cwd,
          "dispatch did not commit the expected bound ACP process")
    fx.track(SESSION)
    return cwd


def host_record(fx, cwd):
    path = fx.board / ".corral-next" / "runs" / TASK / RUN / "acp-host.json"
    # Bounded control record, not provider logs.
    check(path.resolve(strict=True) == path, "invalid host record path")
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as file:
        info = os.fstat(file.fileno())
        check(stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid()
              and stat.S_IMODE(info.st_mode) == 0o600, "invalid private host record")
        data = file.read(64 * 1024 + 1)
    check(len(data) <= 64 * 1024, "oversize host record")
    record = json.loads(data)
    binding = record["binding"]
    check(record["version"] == 1 and record["session_id"] == SESSION and record["role"] == "worker"
          and record["harness"] == "acp" and record["configured_harness"] == "agy"
          and record["profile"] == PROFILE and record["cwd"] == str(cwd) and record["interaction"] == "attended"
          and binding["task"] == TASK and binding["run"] == RUN and binding["root"] == str(fx.board)
          and binding["actor"] == "agent",
          "host record does not match dispatched worker identity")
    return record


def check_permissions(owner):
    reply = owner.rpc("detail.get", {"kind": "session_cards", "id": SESSION}, timeout=5)
    check(reply["body"]["kind"] == "session_cards", "unexpected session cards response")
    if any(card["kind"] == "permission" for card in reply["body"]["body"].get("cards", [])):
        raise live.Blocked("agy requested a permission in Auto; fixture does not grant it")


def wait_turn(fx, owner, cwd, cmd_id, timeout):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        record = host_record(fx, cwd)
        receipt = record.get("last_input") or {}
        if record["status"] == "ready" and not record.get("active_input") and receipt.get("cmd_id") == cmd_id:
            check(receipt.get("status") == "completed", "worker turn did not complete")
            return record
        if record["status"] in ("lost", "stopped"):
            raise smoke.SmokeError("worker host stopped before a completed turn")
        if record["status"] == "ready":
            check_permissions(owner)
        time.sleep(0.25)
    raise smoke.SmokeError("worker turn did not complete before deadline")


def expand_prompt(owner, continuation):
    # Session pages contain a clipped preview followed by an opaque token for
    # the complete serialized item, starting at offset zero (not after preview).
    total = continuation["bytes"]
    check(type(total) is int and 0 < total <= 64 * 1024, "invalid initial prompt item size")
    fragments, seen = [], set()
    offset = 0
    token = continuation["token"]
    while token is not None:
        check(isinstance(token, str) and 0 < len(token) <= 2048 and token not in seen
              and len(seen) < 17, "invalid initial prompt item continuation")
        seen.add(token)
        reply = owner.rpc("detail.get", {"kind": "session_item", "id": SESSION, "token": token}, timeout=5)
        check(reply["body"]["kind"] == "session_item", "unexpected initial prompt item response")
        page = reply["body"]["body"]
        fragment = page["json"].encode("utf-8")
        check(page["offset"] == offset and page["bytes"] == total
              and 0 < len(fragment) <= 4096 and offset + len(fragment) <= total,
              "invalid initial prompt item fragment")
        fragments.append(fragment)
        offset += len(fragment)
        token = page.get("next")
        check((token is None) == (offset == total), "incomplete initial prompt item")
    check(offset == total, "missing initial prompt item fragments")
    item = json.loads(b"".join(fragments))
    check(isinstance(item, dict) and item.get("kind") == "text" and isinstance(item.get("text"), str),
          "initial prompt item did not expand to text")
    return item["text"]


def initial_input(owner, marker, criteria, initial_sha256, result):
    # Real tool output can push the first input to an older page. Inspect only
    # synthetic user input; never print provider items (including on failure).
    cursor = None
    inputs = []
    seen = set()
    for _ in range(32):
        params = {"kind": "session", "id": SESSION}
        if cursor:
            params["page"] = cursor
        reply = owner.rpc("detail.get", params, timeout=5)
        check(reply["body"]["kind"] == "session", "unexpected worker transcript response")
        page = reply["body"]["body"]
        check(page["id"] == SESSION and page["role"] == "worker" and page["task"] == TASK
              and page["run"] == RUN and page["host"] == "running", "unexpected worker transcript identity")
        inputs.extend(m for m in page["messages"] if m["author"] == "user")
        cursor = reply["next"]
        if cursor is None:
            break
        check(cursor not in seen, "repeated transcript cursor")
        seen.add(cursor)
    else:
        raise smoke.SmokeError("worker transcript exceeded verification page limit")
    # The app projection maps the host's dispatch origin to wire `other`.
    check(len(inputs) == 1 and inputs[0]["id"] == f"{SESSION}/input/{INITIAL}"
          and inputs[0]["input"]["id"] == INITIAL and inputs[0]["input"]["origin"] == "other",
          "expected one durable dispatch input")
    items = inputs[0]["items"]
    kinds = [item["kind"] for item in items]
    # The bound ACP host journals the exact session/prompt argument as one
    # text block. Do not include tool results or later turns in this check.
    check(kinds in (["text"], ["text", "continuation"]), "unexpected initial prompt item shape")
    continued = len(items) == 2
    prompt = expand_prompt(owner, items[1]) if continued else items[0]["text"]
    facts = {
        "expanded_item": continued,
        "matches_bound_input": hashlib.sha256(prompt.encode("utf-8")).hexdigest() == initial_sha256,
        "fresh_nonce_absent": marker not in prompt,
        "full_criteria_present": criteria in prompt,
        "reference_metadata_present": f"\n- {REFERENCE} (reference) — fresh-title.txt (" in prompt,
        "task_run_binding_present": f"\n## Task binding\n\nTask: {TASK}\nRun: {RUN}\n" in prompt,
    }
    result["initial_prompt"] = facts  # No transcript, hashes, or fresh title in evidence.
    check(facts["matches_bound_input"], "initial transcript does not match the host-bound input")
    check(facts["fresh_nonce_absent"], "initial prompt leaked the fresh title")
    check(facts["full_criteria_present"], "initial prompt omitted full criteria")
    check(facts["reference_metadata_present"], "initial prompt omitted reference metadata")
    check(facts["task_run_binding_present"], "initial prompt omitted task/run binding")


def verify_workspace(fx, cwd, base, marker, config_digest):
    def git(at, *args):
        return command(["git", *args], at, fx.env, "verify fixture Git state")

    check(cwd.resolve(strict=True) == cwd and git(cwd, "rev-parse", "--show-toplevel").strip() == str(cwd)
          and git(cwd, "symbolic-ref", "--short", "HEAD").strip() == f"corral/{TASK}", "wrong worker checkout identity")
    head = git(cwd, "rev-parse", "HEAD").strip()
    check(re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", head) and head != base
          and git(cwd, "merge-base", base, head).strip() == base
          and git(cwd, "diff", "--name-only", base, head, "--").splitlines() == ["dedupe.py"]
          and git(cwd, "ls-tree", head, "--", "dedupe.py").startswith("100644 blob ")
          and not git(cwd, "status", "--porcelain", "--untracked-files=all", "--ignored"),
          "worker did not commit only dedupe.py in a clean checkout")
    # Git --ignored can report the linked checkout itself even with a directory
    # exclusion. Its files and Git identity were checked above; no other dirt is allowed.
    base_status = git(fx.repo, "status", "--porcelain", "--untracked-files=all", "--ignored", "--",
                      ".", ":(exclude).worktrees").splitlines()
    check(base_status in ([], [f"!! .worktrees/{TASK}/"]), "unexpected files in base checkout")
    check(set(git(fx.repo, "for-each-ref", "--format=%(refname)").splitlines()) ==
          {"refs/heads/trunk", f"refs/heads/corral/{TASK}"}
          and git(fx.repo, "rev-parse", "refs/heads/trunk").strip() == base
          and {line for line in git(fx.repo, "worktree", "list", "--porcelain").splitlines()
               if line.startswith("worktree ")} == {f"worktree {fx.repo}", f"worktree {cwd}"}
          and set(cwd.parent.iterdir()) == {cwd}, "unexpected fixture branch, worktree, or base change")
    config = fx.board / ".corral-next" / "corral.toml"
    check(config.resolve(strict=True) == config and config.stat().st_size < 64 * 1024
          and hashlib.sha256(config.read_bytes()).hexdigest() == config_digest, "fixture config was modified")
    source = cwd / "dedupe.py"
    info = source.lstat()
    check(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and info.st_size <= 4096
          and source.read_text(encoding="utf-8").splitlines()[:2] == [f"# {FIRST_COMMENT}", f"# {marker}"],
          "committed source does not contain the fresh reference title")
    return head


def report_ref(view, events):
    check(view["task"]["status"] == "running" and len(view["runs"]) == 1
          and view["runs"][0]["head_sha"] is None and not view["checks"]
          and not any(e["kind"] in ("done", "gate", "landed") for e in events),
          "first turn performed an early submission, gate, or landing")
    reports = [a for a in view["artifacts"] if a["kind"] == "report"]
    check(len(reports) == 1 and reports[0]["by"] == "agent" and reports[0]["task"] == TASK
          and reports[0]["title"] == "Worker report", "expected exactly one worker report")
    report = reports[0]
    ref = f"{TASK}:{report['id']}"
    receipts = [e for e in events if e["kind"] == "artifact" and e["detail"].get("reference") == ref]
    check(len(receipts) == 1 and receipts[0]["actor"] == "agent" and receipts[0]["run"] == RUN
          and receipts[0]["task"] == TASK and receipts[0]["detail"]["sha256"] == report["sha256"],
          "report attachment did not carry the worker task/run binding")
    return ref, report["sha256"]


def run(args, result):
    with live.live_fixture(args) as fx:
        result.update(stage="fixture_setup", host_version=fx.host_version)
        marker = f"worker-{secrets.token_hex(12)}"
        base, gates, body, reference, criteria, config_digest = seed(fx, marker)
        fx.start()
        with fx.owner() as owner:
            result["stage"] = "dispatch"
            cwd = dispatch(fx, args, body, reference)

            result["stage"] = "startup_and_initial_turn"
            if task_cli(fx, "show", TASK)["task"]["status"] == "blocked":
                raise live.Blocked("Corral blocked initial ACP delivery; rejection does not establish an auth cause")
            record = wait_turn(fx, owner, cwd, INITIAL, args.turn_timeout)
            settings = record["settings"]
            modes = [option["current_value"] for option in settings["options"] if option.get("category") == "mode"]
            check(settings["requested"].get("mode") == args.mode and modes == [args.mode],
                  "actual worker did not record the requested effective Auto mode")
            result["mode_acknowledged"] = True

            result["stage"] = "initial_evidence"
            initial_input(owner, marker, criteria, record["binding"]["initialSha256"], result)
            head = verify_workspace(fx, cwd, base, marker, config_digest)
            ref, digest = report_ref(task_cli(fx, "show", TASK), task_cli(fx, "log", TASK))

            def artifact(ref):
                check(isinstance(ref, str) and re.fullmatch(rf"{TASK}:[1-9][0-9]*", ref), "invalid fixture artifact reference")
                return fx.cli("artifact", "show", ref)

            check(hashlib.sha256(artifact(ref).encode()).hexdigest() == digest, "report bytes mismatch catalog digest")
            result.update(provider_turn="verified_fixture_effects", authentication="usable_for_initial_turn")
            result["stage"] = "explicit_submission_and_gate"

            def cli(*argv):
                value = task_cli(fx, *argv)
                if argv[0] == "log" and not any(e["kind"] == "ready" and e["run"] == RUN for e in value):
                    check_permissions(owner)
                return value

            # Three independent commands before continuation; then bound done,
            # exact Review SHA, gate event/check/log markers, and unchanged trunk.
            worker.TIMEOUT = args.turn_timeout
            worker.submit_and_verify(owner, cli, artifact, fx.repo, cwd, fx.env, base, gates, marker, ref)
            wait_turn(fx, owner, cwd, f"submit-{marker}", args.turn_timeout)
            check(verify_workspace(fx, cwd, base, marker, config_digest) == head,
                  "candidate changed after explicit submission")
            # Recheck after the continuation ends; a valid early gate receipt
            # alone would miss duplicate or out-of-scope effects later in the turn.
            events = task_cli(fx, "log", TASK)
            kinds = [e["kind"] for e in events]
            check(kinds.count("done") == kinds.count("gate") == 1
                  and not set(kinds).intersection({"landed", "forced", "review_started", "verdict", "moved"}),
                  "unexpected additional submission, review action, or landing")
            final = task_cli(fx, "show", TASK)
            reports = [a for a in final["artifacts"] if a["kind"] == "report"]
            check(final["task"]["status"] == "review" and len(final["runs"]) == len(reports) == 1
                  and final["runs"][0]["head_sha"] == head
                  and f"{TASK}:{reports[0]['id']}" == ref and reports[0]["sha256"] == digest,
                  "review candidate or bound report changed after the gate")

            result["stage"] = "cleanup"
            stopped = task_cli(fx, "stop", TASK)["run"]
            check(stopped["id"] == RUN and stopped["outcome"] == "stopped", "wrong worker stopped")
            fx.forget(SESSION)
            result.update(candidate_sha=head, report=ref, independent_checks=3, gate="pass", landed=False)


def positive_timeout(raw):
    value = int(raw)
    if not 10 <= value <= 300:
        raise argparse.ArgumentTypeError("must be between 10 and 300 seconds")
    return value


def main():
    parser = argparse.ArgumentParser(description=__doc__, epilog=
        "Supply candidate installed host/CLI/daemon and authenticated agy executable. Only agy receives "
        "the invoker's native HOME/XDG paths; prefer a disposable authenticated account. Auto can act "
        "without asking; this fixture does not prove OS isolation. No provider output or auth material is printed.")
    live.add_live_args(parser, "agy")
    parser.add_argument("--mode", choices=("auto",), default="auto", help="this worker acceptance requires Auto")
    parser.add_argument("--turn-timeout", type=positive_timeout, default=120, metavar="SECONDS")
    args = parser.parse_args()
    result = {"fixture": "agy-auto-worker", "stage": "preflight", "authentication": "undetermined"}
    try:
        if not args.allow_live_provider:
            raise live.Blocked("explicit --allow-live-provider is required; no fixture or provider started")
        run(args, result)
    except KeyboardInterrupt:
        result.update(status="UNVERIFIED", reason="interrupted")
        code = 130
    except live.Blocked as error:
        result.update(status="BLOCKED", reason=str(error))
        code = 2
    except smoke.SmokeError as error:
        result.update(status="UNVERIFIED", reason=str(error))
        code = 1
    except (*smoke.LOCAL_ERRORS, IndexError) as error:
        result.update(status="UNVERIFIED", reason=f"local I/O or malformed candidate response ({type(error).__name__})")
        code = 1
    else:
        result.update(status="PASS", stage="complete", authentication="usable_for_fixture")
        code = 0
    print(json.dumps(result, sort_keys=True))
    return code


if __name__ == "__main__":
    sys.exit(main())
