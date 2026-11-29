#!/usr/bin/env python3
"""Local deterministic worker bridge. Never runs a provider or Git."""
import hashlib
import json
import os
from pathlib import Path
import signal
import socket
import stat
import sys

assert sys.argv[1:3] == ["acp-host", "--spec"] and len(sys.argv) == 4
spec_path = Path(sys.argv[3])
assert stat.S_IMODE(spec_path.stat().st_mode) == 0o600
spec = json.loads(spec_path.read_text())
binding = spec["binding"]
task, run = binding["task"], binding["run"]
assert spec["role"] == "worker" and "checkout" not in spec
assert spec["profile"] == "example" and spec["harness"] == "example-acp"
assert spec["argv"] == ["not-a-provider", "unchanged $1"]
assert spec["options"] == {"mode": "native-override", "model": "native-model", "effort": "native-effort"}
assert Path.cwd() == Path(spec["cwd"])
assert binding["actor"] == "agent"
assert spec["interaction"] == ("unattended" if run == "R2" else "attended")
assert {k: v for k, v in os.environ.items() if k.startswith("CORRAL_")} == {
    "CORRAL_NEXT_ROOT": binding["root"], "CORRAL_TASK": task, "CORRAL_RUN": run, "CORRAL_ACTOR": "agent",
}
assert "WORKER_PROJECT_ONLY" not in os.environ
assert len(spec["activationToken"]) == 64
identity = dict(harness="acp", profile=spec["profile"], role="reviewer" if run == "R3" else "worker",
                session_id=spec["sessionId"], pid=os.getpid(), instance_id=spec["instanceId"],
                generation=spec["instanceId"], cwd=spec["cwd"])
record = Path(spec["dir"]) / "acp-host.json"
socket_path = Path(spec["socket"])
incoming = "initial:" + run
admitted = False


def state(status, **extra):
    tmp = record.with_suffix(".tmp")
    with os.fdopen(os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "w") as f:
        json.dump(dict(identity, version=1, socket=spec["socket"], binding=binding, status=status,
                       configured_harness=spec["harness"], interaction=spec["interaction"], **extra), f)
    tmp.replace(record)


signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
try:
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as srv:
        srv.bind(spec["socket"])
        srv.listen()
        srv.settimeout(8)
        state("starting")
        while True:
            conn, _ = srv.accept()
            with conn, conn.makefile() as inp:
                conn.settimeout(3)
                verified = False
                for line in inp:
                    req = json.loads(line)
                    command, args = req["command"], req["args"]
                    stopping = command == "shutdown"
                    if command == "hello":
                        verified = True
                        result = dict(identity, protocol=2, task=task, run=run, initial_admitted=admitted)
                    else:
                        assert verified, "mutating requests must reuse the verified connection"
                        if stopping:
                            result = {"shutting_down": True}
                        elif command in ("acp_worker_initial", "acp_worker_initial_status"):
                            assert args["input_id"] == incoming
                            assert args["instance_id"] == spec["instanceId"]
                            assert args["activation_token"] == spec["activationToken"]
                            if command == "acp_worker_initial":
                                assert not admitted
                                assert hashlib.sha256(args["text"].encode()).hexdigest() == binding["initialSha256"]
                                admitted = True
                                state("ready")
                                if run == "R5":
                                    break  # Receipt lost after the initial write; never retry.
                            result = dict(request_id=incoming, input=incoming,
                                          disposition="started" if admitted else "rejected")
                            result.update({"turn": 1} if admitted else {"reason": "initial_not_received"})
                        elif command == "submit_input":
                            assert admitted and args["origin"] == "owner"
                            result = dict(request_id=req["id"], input=args["input_id"], disposition="started", turn=2)
                            if args["text"] == "wrong-receipt":
                                result["input"] = "other-input"
                            if args["text"] == "reject-reply":
                                result.update(disposition="rejected", reason="untrusted host text")
                        elif command == "cancel":
                            result = {"requested": True}
                        else:
                            raise AssertionError(command)
                    conn.sendall((json.dumps(dict(version=2, id=req["id"], ok=True, result=result)) + "\n").encode())
                    if stopping:
                        sys.exit(0)
finally:
    if record.exists():
        state("stopped", **({"writer_unexposed": True} if not admitted and run != "R4" else {}))
    socket_path.unlink(missing_ok=True)
