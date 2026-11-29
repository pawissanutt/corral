#!/usr/bin/env python3
"""Minimal, POSIX-only ACP v1 stdio probe (not an agent sandbox)."""

import argparse
import json
import os
import re
import select
import signal
import subprocess
import sys
import time


MAX_FRAME = 1024 * 1024
MAX_WIRE = 4 * MAX_FRAME  # per direction, over the whole run
MAX_TEXT = 16 * 1024  # characters of displayed model output
STOP_REASONS = ("end_turn", "max_tokens", "max_turn_requests", "refusal", "cancelled")


class PilotError(Exception):
    """Only raise with fixed diagnostics, never raw wire data or argv."""


class Usage(argparse.ArgumentParser):
    def error(self, message):
        # argparse's normal errors can echo prompt text or command arguments.
        super().error("invalid arguments; see --help")


def arguments(argv):
    parser = Usage(
        prog="client.py",
        usage=("%(prog)s --cwd PATH [--prompt TEXT] [--mode ID] [--timeout SECONDS] [--no-text] "
               "[--cancel-on-update] -- AGENT acp"),
        description="Start an ACP v1 session and optionally run one prompt.",
        epilog=("Agent stderr and RPC error details are suppressed. Use --no-text to omit "
                "model output; do not put secrets on the command line. Only run trusted "
                "agents in an appropriate directory: the pilot denies ACP permission "
                "requests but does not sandbox the agent's own tools."),
        allow_abbrev=False,
    )
    parser.add_argument("--cwd", required=True, metavar="PATH", help="agent and session working directory")
    parser.add_argument("--prompt", metavar="TEXT", help="one text prompt; omit for a session-only probe")
    parser.add_argument("--mode", metavar="ID",
                        help="set and verify an advertised native mode before prompting; omit to leave it unchanged")
    parser.add_argument("--timeout", type=float, default=60, metavar="SECONDS",
                        help="whole protocol deadline (default: 60, maximum: 300)")
    parser.add_argument("--no-text", action="store_true", help="omit response text from the JSON summary")
    parser.add_argument("--cancel-on-update", action="store_true",
                        help="requires --prompt; request cancellation on the first session update")
    end = argv.index("--") if "--" in argv else len(argv)
    args = parser.parse_args(argv[:end])
    command = argv[end + 1:]
    if (not command or not 0 < args.timeout <= 300 or
            (args.cancel_on_update and args.prompt is None) or
            (args.mode is not None and not wire_id(args.mode))):
        parser.error("missing command, invalid timeout or mode, or cancellation without a prompt")
    return args, command


def wire_id(value):
    return isinstance(value, str) and 0 < len(value) <= 4096 and value.isprintable()


def obj(value):
    return value if isinstance(value, dict) else {}


def unique_ids(values, field):
    if not isinstance(values, list):
        return None
    ids = [obj(entry).get(field) for entry in values]
    if not all(wire_id(value) for value in ids) or len(set(ids)) != len(ids):
        return None
    return set(ids)


def mode_choice(opened):
    """Return (setter, config ID, current, offered) for an unambiguous advertised mode."""
    config = opened.get("configOptions")
    if config is not None:
        ids = unique_ids(config, "id")
        if ids is None:
            return None
        native = [entry for entry in config if entry.get("category") == "mode"]
        if native:
            if len(native) != 1 or native[0].get("type") != "select":
                return None
            option = native[0]
            entries = option.get("options")
            if not isinstance(entries, list):
                return None
            values = []
            for entry in entries:
                group = obj(entry).get("options")
                if wire_id(obj(entry).get("group")) and isinstance(group, list) and "value" not in entry:
                    values.extend(group)
                else:
                    values.append(entry)
            available = unique_ids(values, "value")
            current = option.get("currentValue")
            if available and wire_id(current) and current in available:
                return "set_config_option", option["id"], current, available
            return None
        if "legacy:mode" in ids:
            return None
    modes = obj(opened.get("modes"))
    available = unique_ids(modes.get("availableModes"), "id")
    current = modes.get("currentModeId")
    if available and wire_id(current) and current in available:
        return "set_mode", None, current, available
    return None


def deny_permission(params):
    # Only select an unambiguous deny-once option. Never persist a decision;
    # if none is offered, return cancelled rather than selecting any other ID.
    options = params.get("options") if isinstance(params, dict) else None
    if isinstance(options, list):
        ids = {}
        for option in options:
            if isinstance(option, dict) and isinstance(option.get("optionId"), str):
                option_id = option["optionId"]
                ids[option_id] = None if option_id in ids else option.get("kind")
        for option_id, kind in ids.items():
            if option_id and kind == "reject_once":
                return {"outcome": {"outcome": "selected", "optionId": option_id}}
    return {"outcome": {"outcome": "cancelled"}}


class Pilot:
    def __init__(self, process, deadline, interrupted):
        self.reader = process.stdout.fileno()
        self.writer = process.stdin.fileno()
        os.set_blocking(self.reader, False)
        os.set_blocking(self.writer, False)
        self.deadline = deadline
        self.interrupted = interrupted
        self.incoming = 0
        self.outgoing = 0
        self.buffer = bytearray()
        self.request_id = 0
        self.denials = 0
        self.session_id = None
        self.mode_update = None
        self.config_update = None
        self.observe = False
        self.cancel_on_update = False
        self.cancel_sent = False
        self.text = []
        self.text_left = MAX_TEXT
        self.text_truncated = False

    def remaining(self):
        if self.interrupted():
            raise PilotError("interrupted")
        remaining = self.deadline - time.monotonic()
        if remaining <= 0:
            raise PilotError("deadline exceeded")
        return remaining

    def ready(self, fd, event):
        poller = select.poll()
        poller.register(fd, event)
        while not poller.poll(max(1, int(min(self.remaining(), 0.1) * 1000))):
            pass
        self.remaining()

    def send(self, message):
        frame = json.dumps({"jsonrpc": "2.0", **message}, separators=(",", ":")).encode("ascii") + b"\n"
        self.outgoing += len(frame)
        if len(frame) > MAX_FRAME or self.outgoing > MAX_WIRE:
            raise PilotError("outbound ACP traffic limit exceeded")
        pending = memoryview(frame)
        while pending:
            self.ready(self.writer, select.POLLOUT)
            try:
                pending = pending[os.write(self.writer, pending):]
            except BlockingIOError:
                continue
            except BrokenPipeError:
                raise PilotError("agent closed its ACP input") from None

    def receive(self):
        while True:
            self.remaining()
            end = self.buffer.find(b"\n")
            if end >= 0:
                if end + 1 > MAX_FRAME:
                    raise PilotError("ACP frame limit exceeded")
                frame = self.buffer[:end]
                del self.buffer[:end + 1]
                break
            if len(self.buffer) >= MAX_FRAME:
                raise PilotError("ACP frame limit exceeded")
            self.ready(self.reader, select.POLLIN)
            try:
                data = os.read(self.reader, 65536)
            except BlockingIOError:
                continue
            if not data:
                raise PilotError("agent closed its ACP output before replying")
            self.incoming += len(data)
            if self.incoming > MAX_WIRE:
                raise PilotError("inbound ACP traffic limit exceeded")
            self.buffer.extend(data)
        try:
            message = json.loads(frame.decode("utf-8"))
        except (ValueError, RecursionError):
            raise PilotError("agent emitted invalid ACP JSON") from None
        if not isinstance(message, dict) or message.get("jsonrpc") != "2.0":
            raise PilotError("agent emitted an invalid ACP message")
        return message

    def notification(self, message):
        if message["method"] != "session/update" or self.session_id is None:
            return
        params = message.get("params")
        if not isinstance(params, dict) or params.get("sessionId") != self.session_id:
            return
        update = params.get("update")
        kind = update.get("sessionUpdate") if isinstance(update, dict) else None
        if not isinstance(kind, str) or not kind:
            return
        if kind == "current_mode_update":
            self.mode_update = update.get("currentModeId")
        elif kind == "config_option_update":
            self.config_update = update  # distinguish absent update from malformed configOptions
        if self.cancel_on_update and not self.cancel_sent:
            self.send({"method": "session/cancel", "params": {"sessionId": self.session_id}})
            self.cancel_sent = True
        if not self.observe or kind != "agent_message_chunk":
            return
        content = update.get("content")
        if not isinstance(content, dict) or content.get("type") != "text":
            return
        text = content.get("text")
        if isinstance(text, str) and text:
            if len(text) > self.text_left:
                self.text_truncated = True
            if self.text_left:
                piece = text[:self.text_left]
                self.text.append(piece)
                self.text_left -= len(piece)

    def service(self, message):
        if "method" not in message:
            return False
        method = message["method"]
        message_id = message.get("id")
        if not isinstance(method, str):
            raise PilotError("agent emitted an invalid ACP method")
        if "id" not in message:
            self.notification(message)
        elif type(message_id) not in (int, str):
            raise PilotError("agent emitted an invalid ACP request ID")
        elif method == "session/request_permission":
            result = ({"outcome": {"outcome": "cancelled"}} if self.cancel_sent
                      else deny_permission(message.get("params")))
            self.send({"id": message_id, "result": result})
            self.denials += 1
        else:
            # Includes all fs/* and terminal/* requests, even if sent
            # despite our disabled capabilities.
            self.send({"id": message_id, "error": {"code": -32601, "message": "Method not found"}})
        return True

    def request(self, method, params):
        self.request_id += 1
        self.send({"id": self.request_id, "method": method, "params": params})
        while True:
            message = self.receive()
            if self.service(message):
                continue
            message_id = message.get("id")
            if type(message_id) is not int or message_id != self.request_id:
                raise PilotError("agent replied with an unexpected ACP response ID")
            if "error" in message:
                raise PilotError("agent returned an RPC error (details omitted)")
            result = message.get("result")
            if not isinstance(result, dict):
                raise PilotError("agent returned an invalid ACP result")
            return result

    def set_mode(self, opened, choice, target):
        if choice is None or target not in choice[3]:
            raise PilotError("requested mode was not unambiguously advertised")
        setter, config_id, _, _ = choice
        params = {"sessionId": self.session_id}
        if setter == "set_mode":
            self.mode_update = None
            self.request("session/set_mode", {**params, "modeId": target})
            # An empty v1 RPC success is not evidence of the effective mode.
            # A same-session notification can precede or follow that reply.
            while self.mode_update != target:
                if not self.service(self.receive()):
                    raise PilotError("unexpected ACP response while verifying mode")
            return self.mode_update

        def verified(result):
            before = unique_ids(opened["configOptions"], "id")
            after = unique_ids(result.get("configOptions"), "id")
            if after is None or not before <= after:
                return False
            selected = mode_choice(result)
            return selected is not None and selected[:3] == (setter, config_id, target)

        self.config_update = None
        result = self.request("session/set_config_option", {**params, "configId": config_id, "value": target})
        if not verified(result) or (self.config_update is not None and not verified(self.config_update)):
            raise PilotError("agent did not acknowledge the requested mode")
        return target


def terminate(process):
    # Do not reap the leader before signaling the group: it may already have
    # exited while same-group helpers still hold its pipes open.
    for sig in (signal.SIGTERM, signal.SIGKILL):
        try:
            os.killpg(process.pid, sig)
        except ProcessLookupError:
            break
        if sig == signal.SIGTERM:
            time.sleep(0.15)
    process.stdin.close()
    process.stdout.close()
    try:
        process.wait(timeout=1)
    except subprocess.TimeoutExpired:
        raise PilotError("could not reap the agent after SIGKILL") from None


def main(argv):
    args, command = arguments(argv)
    interrupted = 0

    def stop(signum, _frame):
        nonlocal interrupted
        interrupted = signum

    signal.signal(signal.SIGINT, stop)
    signal.signal(signal.SIGTERM, stop)
    phase = "launch"
    deadline = time.monotonic() + args.timeout
    try:
        cwd = os.path.abspath(args.cwd)
        process = subprocess.Popen(command, cwd=cwd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                   stderr=subprocess.DEVNULL, start_new_session=True)
        try:
            phase = "initialize"
            pilot = Pilot(process, deadline, lambda: interrupted)
            result = pilot.request(phase, {
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": {"readTextFile": False, "writeTextFile": False},
                    "terminal": False,
                },
                "clientInfo": {"name": "corral-acp-pilot", "version": "0.1.0"},
            })
            version = result.get("protocolVersion")
            if type(version) is not int or version != 1:
                raise PilotError("agent did not negotiate protocol v1")
            phase = "session/new"
            result = pilot.request(phase, {"cwd": cwd, "mcpServers": []})
            pilot.session_id = result.get("sessionId")
            if not isinstance(pilot.session_id, str) or not pilot.session_id:
                raise PilotError("agent did not return a session ID")
            summary = {"protocolVersion": 1, "newSession": True}
            choice = mode_choice(result)
            actual_mode = choice[2] if choice else None
            summary["modeSelection"] = "unchanged"
            if args.mode is not None:
                phase = "mode verification"
                actual_mode = pilot.set_mode(result, choice, args.mode)
                summary["modeSelection"] = choice[0]
            # Do not print catalogs, arbitrary labels, or unrestricted wire IDs.
            summary["mode"] = actual_mode if actual_mode and re.fullmatch(r"[A-Za-z0-9_.:-]{1,64}", actual_mode) else None
            if args.prompt is not None:
                phase = "session/prompt"
                pilot.observe = not args.no_text
                pilot.cancel_on_update = args.cancel_on_update
                result = pilot.request(phase, {
                    "sessionId": pilot.session_id,
                    "prompt": [{"type": "text", "text": args.prompt}],
                })
                reason = result.get("stopReason")
                if reason not in STOP_REASONS:
                    raise PilotError("agent returned an unknown stop reason")
                summary["stopReason"] = reason
                if args.cancel_on_update:
                    summary["cancelSent"] = pilot.cancel_sent
                if pilot.observe:
                    summary.update(text="".join(pilot.text), textTruncated=pilot.text_truncated)
            summary["permissionRequestsDenied"] = pilot.denials
        finally:
            terminate(process)
        if not interrupted:
            phase = "summary"
            # ASCII JSON escapes terminal controls in untrusted model text.
            print(json.dumps(summary), flush=True)
    except PilotError as error:
        if not interrupted:
            print(f"ACP pilot ({phase}): {error}", file=sys.stderr)
        return 128 + interrupted if interrupted else 1
    except (OSError, ValueError):
        if not interrupted:
            print(f"ACP pilot ({phase}): local I/O or process error (details omitted)", file=sys.stderr)
        return 128 + interrupted if interrupted else 1
    if interrupted:
        print("ACP pilot: interrupted", file=sys.stderr)
        return 128 + interrupted
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
