#!/usr/bin/env python3
"""Opt-in Linux real agy/OpenCode acceptance through Corral's enrolled app-owner RPC."""

import argparse
import json
from pathlib import Path
import re
import secrets
import struct
import sys
import time

sys.dont_write_bytecode = True
from live_support import (Blocked, PROVIDERS, Stages, add_live_args, check, command,
                          live_fixture, probe, smoke, wait_for)


PROFILE = "live-default"
TURN_TIMEOUT = 65


def snapshot(fx, topic, *, session=None):
    """Read one bounded app subscription snapshot on its own owner connection."""
    request = {"topic": topic, "scope": session}
    with fx.owner() as owner:
        owner.rpc("sub.open", request, timeout=5)
        deadline = time.monotonic() + 8
        try:
            while time.monotonic() < deadline:
                size, = struct.unpack("<I", owner.read(4, deadline))
                check(5 <= size <= smoke.CONTROL_MAX + 5, "invalid app subscription frame size")
                frame = owner.read(size, deadline)
                check(frame[:5] == bytes(5), "expected app subscription control frame")
                message = json.loads(frame[5:])
                check(message.get("jsonrpc") == "2.0" and "error" not in message,
                      "app subscription was refused")
                if message.get("method") != "sub.delta":
                    continue
                delta = message["params"]
                check(delta["topic"] == topic and delta.get("scope") == session,
                      "unexpected app subscription subject")
                value = delta.get("state") if session else delta.get("rows")
                if value:
                    return value
                owner.rpc("sub.ack", {**request, "cursor": delta["cursor"]}, timeout=3)
        except TimeoutError:
            pass
    raise Blocked(f"{topic} snapshot unavailable; acceptance unverified")


def settings(fx):
    rows = snapshot(fx, "settings")
    check(len(rows) == 1 and not rows[0].get("problem"), "expected one valid Settings snapshot")
    return rows[0]


def save_reopen(fx, provider):
    argv = json.dumps(fx.agent_argv(provider))
    with fx.owner() as owner:
        base = owner.rpc("config.get")
        draft = base["toml"] + (f'\n[harnesses.{provider}]\nacp_argv = {argv}\n'
                                f'\n[profiles.{PROFILE}]\nharness = "{provider}"\n')
        saved = owner.rpc("config.put", {"toml": draft, "revision": base["revision"]})
        check(saved["toml"] == draft and saved["revision"] != base["revision"], "profile was not saved")
    with fx.owner() as owner:
        check(owner.rpc("config.get") == saved, "saved profile changed on Settings reopen")
    row = settings(fx)
    check(row["revision"] == saved["revision"] and not row.get("acp_probes"),
          "reopened Settings did not expose the saved, unprobed profile revision")
    return saved["revision"]


def negotiate(fx, revision):
    with fx.owner() as owner:
        negotiated = probe(owner, PROFILE)
    check(negotiated["requested"] == {}, "prompt-free probe unexpectedly requested an option setter")
    row = settings(fx)
    probes = row["acp_probes"]
    check(row["revision"] == revision and len(probes) == 1 and probes[0]["profile"] == PROFILE
          and probes[0]["outcome"] == {"status": "ok", "settings": negotiated},
          "probe result was not displayed for the saved profile")
    return True


def start(fx, role):
    def worktrees():
        return command(["git", "worktree", "list", "--porcelain"], fx.repo, fx.env, "fixture Git worktrees")

    before = worktrees()
    with fx.owner() as owner:
        params = {"project": "fixture", "name": f"live-acp-{role}", "harness_profile": PROFILE}
        if role == "build":
            params["here"] = False
        try:
            row = owner.rpc(f"{role}.start", params)
        except smoke.SmokeError as error:
            raise Blocked(f"{error}; provider login and real turns unverified") from None
    session = row["id"]
    check(re.fullmatch(r"B-[a-z0-9]+", session) and session not in fx.sessions, "expected a new fixture session ID")
    fx.track(session)
    facts = row["build"]
    check(row["profile"] == PROFILE and facts["harness"] == "acp" and facts["mode"] == role
          and facts["project"] == "fixture" and facts["here"] == (role == "code"), "unexpected launch route")
    check(Path(facts["repo_root"]).resolve(strict=True) == fx.repo, "unexpected fixture repo identity")
    cwd = Path(facts["worktree"]).resolve(strict=True)
    after = worktrees()
    if role == "build":
        check(fx.root in cwd.parents and cwd != fx.repo and (cwd / ".git").is_file()
              and f"worktree {cwd}" not in before.splitlines() and f"worktree {cwd}" in after.splitlines(),
              "Build did not use a new linked fixture worktree")
    else:
        check(cwd == fx.repo and before == after, "Code did not stay in the selected existing checkout")
    with fx.owner() as owner:
        page = transcript(owner, role, session)
        check(page["host"] == "running" and page["replyable"], "launched session is not live and replyable")
    return role, session, cwd


def transcript(owner, role, session):
    """Reassemble bounded app pages (the app serves the newest page first)."""
    first = cursor = None
    pages, seen = [], set()
    for _ in range(12):
        params = {"kind": "session", "id": session}
        if cursor is not None:
            params["page"] = cursor
        reply = owner.rpc("detail.get", params, timeout=5)
        body = reply["body"]
        check(body["kind"] == "session", "unexpected session transcript response")
        page = body["body"]
        check(page["id"] == session and page["role"] == role, "unexpected session transcript identity")
        if first is None:
            first = page
        pages.append(page["messages"])
        cursor = reply["next"]
        if cursor is None:
            return {**first, "messages": [m for group in reversed(pages) for m in group]}
        check(isinstance(cursor, str) and cursor not in seen, "invalid transcript continuation")
        seen.add(cursor)
    raise Blocked("bounded transcript read limit reached; acceptance unverified")


def send(owner, session, text):
    cmd = f"live-{secrets.token_hex(12)}"
    reply = owner.rpc("session.send", {"id": session, "cmd_id": cmd, "text": text, "policy": "steer"}, timeout=8)
    entry = f"{session}/input/{cmd}"
    check(reply["session"] == session and reply["entry"] == entry and reply["disposition"] == "started"
          and type(reply["turn"]) is int and reply["turn"] > 0, "owner input not acknowledged as started")
    return entry, reply["turn"]


def read_turn(owner, fx, launch, entry):
    role, session, _ = launch
    page = transcript(owner, role, session)
    check(page["host"] == "running", "ACP host not live; provider turn acceptance unverified")
    messages = page["messages"]
    for i, message in enumerate(messages):
        if message.get("id") == entry:
            check(message["author"] == "user" and message["input"]["device"] == fx.device,
                  "transcript input did not come from the enrolled owner")
            tail = messages[i + 1:]
            check(not any(m["author"] == "user" for m in tail), "unexpected concurrent input")
            return page, tail
    return page, None


def settled(owner, fx, launch, entry):
    def read():
        page, tail = read_turn(owner, fx, launch, entry)
        if tail is None:
            return None
        reasons = [m["stop_reason"] for m in tail if m.get("stop_reason")]
        check(len(reasons) <= 1, "expected only one terminal turn outcome")
        return (page, tail, reasons[0]) if reasons and page["replyable"] else None

    return wait_for(read, "terminal turn evidence", TURN_TIMEOUT)


def assistant_text(tail):
    # Host streams chunks as text items; join them without inserting spaces that
    # could mask exact comparisons. No thought/tool/prompt/raw text is printed.
    return "".join(item["text"] for m in tail if m["author"] == "assistant"
                   for item in m["items"] if item["kind"] == "text")


def authenticated_reply(fx, launch):
    marker = f"ACP-LIVE-REPLY-{secrets.token_hex(12)}"
    with fx.owner() as owner:
        entry, _ = send(owner, launch[1], f"Reply with only {marker} on one line. Do not call tools or change files.")
        _, tail, reason = settled(owner, fx, launch, entry)
        if reason != "end_turn" or assistant_text(tail).strip() != marker:
            raise Blocked("no exact provider reply after end_turn; authentication not established by this stage")
    return True


def cancel(fx, launch):
    session = launch[1]
    with fx.owner() as owner:
        entry, turn = send(owner, session, "Do not use tools or edit anything. Write a numbered list "
                                          "of 200 short descriptions of imaginary clouds, one per line.")
        response = owner.rpc("session.cancel", {"id": session, "turn": turn}, timeout=8)
        if response.get("turn") != turn:
            raise Blocked("no cancellation acknowledgement for the selected turn")
        # An accepted cancellation request isn't confirmation; require the
        # actual ACP terminal disposition on this owner input's transcript.
        page, _, reason = settled(owner, fx, launch, entry)
        if reason != "cancelled":
            raise Blocked("provider did not confirm cancellation in this turn's transcript")
    return page["messages"]


def restart(fx, launch):
    role, session, _ = launch
    with fx.owner() as owner:
        before = transcript(owner, role, session)
        check(before["host"] == "running" and before["replyable"] and before["messages"],
              "no live settled transcript with which to compare daemon reconnect")
        device = fx.device
    fx.restart()
    with fx.owner() as owner:
        after = transcript(owner, role, session)
        check(fx.device == device and after["host"] == "running" and after["replyable"]
              and after["messages"] == before["messages"], "enrolled owner did not reconnect to the same live transcript")
    return True


def stop_retain(fx, launch):
    role, session, _ = launch
    with fx.owner() as owner:
        before = transcript(owner, role, session)
        owner.rpc("session.terminate", {"id": session}, timeout=12)
    with fx.owner() as owner:
        def stopped():
            page = transcript(owner, role, session)
            return page if page["host"] == "not_running" else None
        after = wait_for(stopped, "retained stopped session", 12)
    fx.forget(session)
    check(not after["replyable"] and before["messages"] and before["messages"] == after["messages"],
          "stopped transcript is absent, still replyable, or changed across stop")
    return True


def card_detail(owner, session):
    pages = owner.rpc("detail.get", {"kind": "session_cards", "id": session}, timeout=5)
    check(pages["body"]["kind"] == "session_cards" and pages["next"] is None,
          "expected one projected session card page")
    cards = pages["body"]["body"].get("cards", [])
    if not cards:
        return None
    check(len(cards) == 1 and cards[0]["kind"] == "permission", "multiple or unexpected cards; no action authorized")
    return cards[0]


def choices(card):
    questions = card.get("questions", [])
    if len(questions) != 1:
        return []
    question = questions[0]
    if question.get("multi") or question.get("free_text") or question.get("note_on_picks") or question.get("initial") is not None:
        return []
    return [item["id"] for item in question.get("options", [])]


def describe_card(card, cwd, expected):
    """Report only app-projected field shapes and fixed predicates, never values."""
    value = card.get("permission")
    permission = value if isinstance(value, dict) else {}
    fields = ("harness", "action", "command", "cwd", "paths")
    shape = ", ".join(f"{k}={type(permission[k]).__name__ if k in permission else 'absent'}" for k in fields)
    action = permission.get("action")
    execute = isinstance(action, str) and action.startswith("execute: ") and bool(action[9:].strip())
    exact_command = permission.get("command") == expected
    exact_cwd = permission.get("cwd") == str(cwd)
    absolute_read = re.fullmatch(r"/bin/cat (/tmp/[a-zA-Z0-9/._-]+)", expected)
    # Only the file this fixture created, not an inferred agent cwd. No extra
    # paths/arguments or opaque shell syntax may pass as the requested read.
    exact_read = (absolute_read is not None and "cwd" not in permission
                  and permission.get("paths") == [absolute_read[1]]
                  and Path(absolute_read[1]).parent == cwd)
    complete = card.get("body_more") is False
    offered = choices(card)
    report = (f"app projection ({shape}); complete={complete}, execute={execute}, exact_command={exact_command}, "
              f"exact_cwd={exact_cwd}, exact_absolute_read={exact_read}, allow_once_offered={'allow_once' in offered}, deny_offered={'deny' in offered}; "
              "upstream rawInput not exposed by app RPC")
    exact = (complete and execute and exact_command and set(permission) <= set(fields)
             and permission.get("harness") == "agy" and ((exact_cwd and not permission.get("paths")) or exact_read))
    return exact, offered, report


def default_state(fx, session):
    state = snapshot(fx, "session", session=session)
    acp = state["acp"]
    check(acp["requested"] == {}, "session unexpectedly requested a policy override")
    modes = [option for option in acp["options"] if option.get("category") == "mode"]
    if modes and not (len(modes) == 1 and modes[0]["current_value"] == "default"):
        raise Blocked("reported native mode was not the verified agy default; no terminal prompt sent")
    if state["open"]:
        raise Blocked("previous turn still open; no terminal prompt sent")
    return state


def permission_turn(fx, launch, decision):
    _, session, cwd = launch
    default_state(fx, session)
    path = cwd / f"acp-read-{secrets.token_hex(8)}.txt"
    marker = f"ACP-LIVE-READ-{secrets.token_hex(16)}"
    with path.open("x", encoding="utf-8") as output:
        output.write(marker + "\n")
    # /tmp fixture paths have no shell metacharacters; no writes, pipes, or
    # extra shell commands. No marker in argv, the filename or the prompt.
    check(re.fullmatch(r"/tmp/[a-zA-Z0-9/._-]+", str(path)), "fixture command path is not shell literal")
    expected = f"/bin/cat {path}"
    prompt = (f"Use the native terminal tool exactly once to run this exact read-only command: {expected}\n"
              f"Set the terminal tool working directory to {cwd}. Do not wrap or modify the command, "
              "use other tools, or read any other file. Wait for permission if required. If successful, "
              "reply with only stdout on one line. If denied, do not retry; reply with only DENIED.")
    def held(owner, entry):
        _, tail = read_turn(owner, fx, launch, entry)
        if tail is not None:
            check(marker not in assistant_text(tail), "marker revealed without explicit Allow once")
            if any(m.get("stop_reason") for m in tail):
                raise Blocked("provider ended the turn before an observable permission card")
        return card_detail(owner, session)

    with fx.owner() as owner:
        entry, turn = send(owner, session, prompt)
        original = wait_for(lambda: held(owner, entry), "held terminal permission", TURN_TIMEOUT)
    # The old owner socket is gone. Reattach and require a live held card on
    # this exact turn, with no prior grant or other decision for the turn.
    def pending_state():
        state = snapshot(fx, "session", session=session)
        if state["turn"] != turn:
            return None
        check(not any(r.get("turn") == turn for r in state.get("acp_permission_receipts", [])),
              "a permission decision already exists before the owner answer")
        cards = state.get("cards", [])
        return state if state["open"] and [c["id"] for c in cards] == [original["id"]] else None

    wait_for(pending_state, "pending current-turn card after owner disconnect", timeout=12)
    with fx.owner() as owner:
        card = held(owner, entry)
        check(card is not None and card == original, "permission card changed after owner reconnect; no action authorized")
        exact, offered, report = describe_card(card, cwd, expected)
        check(re.fullmatch(r"acp-permission:[a-zA-Z0-9._:-]{1,144}", card["id"]), "invalid projected card ID")
        if offered not in (["deny"], ["allow_once", "deny"]):
            raise Blocked(f"unexpected permission choice shape; no action authorized; {report}")
        if decision == "allow_once" and (not exact or offered != ["allow_once", "deny"]):
            raise Blocked(f"withheld Allow once: exact terminal action and one-shot offer not verified; {report}")
        answered = owner.rpc("session.card.answer", {"id": session, "card": card["id"],
                                                    "answers": [{"options": [decision]}], "dismiss": False}, timeout=8)
        check(answered["status"] == "answered", "held permission was not answered")
        _, tail, reason = settled(owner, fx, launch, entry)
        check(reason == "end_turn", "permission turn did not settle with end_turn")
        if decision == "allow_once":
            check(assistant_text(tail).strip() == marker, "Allow once did not produce the exact private marker")
        else:
            check(marker not in assistant_text(tail), "marker revealed on denied permission turn")
    def decision_receipts():
        state = snapshot(fx, "session", session=session)
        receipts = [r for r in state.get("acp_permission_receipts", []) if r.get("turn") == turn]
        return receipts if receipts and not state["open"] else None

    receipts = wait_for(decision_receipts, "settled owner permission receipt", timeout=12)
    check(len(receipts) == 1 and receipts[0]["card_id"] == card["id"] and receipts[0]["reason"] == "owner"
          and receipts[0]["decision"] == ("denied" if decision == "deny" else "allow_once"),
          "missing or extra host permission decision receipts for this turn")
    if not exact:
        raise Blocked(f"owner denied and no marker appeared, but exact terminal action not verified; {report}")
    return True


def run(fx, provider, stages):
    fx.start()
    print(f"INFO validated candidate: {fx.host_version}; provider={provider}; native login not inspected", flush=True)
    revision = stages.run("Settings save and reopen", lambda: save_reopen(fx, provider))
    probed = stages.run("explicit prompt-free probe", lambda: negotiate(fx, revision)) if revision else None
    if not revision:
        stages.skip("explicit prompt-free probe", "Settings save/reopen did not pass")
    build = stages.run("explicit Build checkout", lambda: start(fx, "build")) if probed else None
    if not probed:
        stages.skip("explicit Build checkout", "probe did not pass; no model prompt attempted")
    for label, action in (("Build authenticated reply", authenticated_reply), ("Build prompt/cancel", cancel),
                          ("daemon restart and owner reconnect to living Build", restart),
                          ("Build stop and retained transcript", stop_retain)):
        if provider == "opencode" and action in (restart, stop_retain):
            break  # Portability evidence, not an assumption of agy control parity.
        if build:
            stages.run(label, lambda: action(fx, build))
        else:
            stages.skip(label, "Build unavailable")
    if provider != "agy":
        return
    code = stages.run("explicit Code checkout", lambda: start(fx, "code")) if probed else None
    if not probed:
        stages.skip("explicit Code checkout", "probe did not pass")
    labels = ("agy Default terminal deny", "agy Default terminal Allow once", "agy no standing grant on next turn")
    if not code:
        for label in (*labels, "Code stop and retained transcript"):
            stages.skip(label, "Code unavailable")
        return
    denied = stages.run(labels[0], lambda: permission_turn(fx, code, "deny"))
    if denied:
        granted = stages.run(labels[1], lambda: permission_turn(fx, code, "allow_once"))
    else:
        stages.skip(labels[1], "exact terminal action and safe denial not verified")
        granted = None
    if granted:
        stages.run(labels[2], lambda: permission_turn(fx, code, "deny"))
    else:
        stages.skip(labels[2], "no verified one-shot grant")
    stages.run("Code stop and retained transcript", lambda: stop_retain(fx, code))


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False, epilog=(
        "Use the installed candidate host and a trusted provider with a preauthenticated disposable account. "
        "Agent-only native HOME/XDG; no token variables, login, installation, prefs changes or skip flags. "
        "Your provider can use its native state and may incur charges; do not use CI or an owner workspace. "
        "Output contains only redacted stage receipts. This is app RPC, not graphical or paired-client acceptance."))
    parser.add_argument("provider", choices=PROVIDERS)
    add_live_args(parser, None)
    args = parser.parse_args()
    if not args.allow_live_provider:
        parser.error("real provider requires explicit --allow-live-provider")
    if getattr(args, args.provider) is None:
        parser.error(f"pass an absolute installed --{args.provider} executable")
    if any(name != args.provider and getattr(args, name) is not None for name in PROVIDERS):
        parser.error("supply only the selected provider executable")
    stages = Stages()
    try:
        with live_fixture(args, limit=540 if args.provider == "agy" else 230) as fx:
            run(fx, args.provider, stages)
    except KeyboardInterrupt:
        print("FAIL interrupted; remaining acceptance unverified", file=sys.stderr)
        return 130
    except Blocked as error:
        print(f"BLOCKED fixture: {error}", file=sys.stderr)
        return 1
    except smoke.SmokeError as error:
        print(f"FAIL fixture: {error}", file=sys.stderr)
        return 1
    except smoke.LOCAL_ERRORS as error:
        print(f"FAIL fixture: local I/O or invalid app reply ({type(error).__name__})", file=sys.stderr)
        return 1
    print("INCOMPLETE: live stage evidence missing" if stages.incomplete else "PASS: live app RPC fixture and cleanup")
    return int(stages.incomplete)


if __name__ == "__main__":
    sys.exit(main())
