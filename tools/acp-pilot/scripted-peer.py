#!/usr/bin/env python3
"""Private one-turn ACP stdio fixture for interactive-smoke.py. No tools or network."""

import json
import os
import sys


def write(**fields):
    print(json.dumps({"jsonrpc": "2.0", **fields}), flush=True)


def main():
    session = "scripted-acp-smoke"
    state = "initialize"
    for line in sys.stdin:
        request = json.loads(line)
        method, params = request["method"], request["params"]
        if method == "session/cancel" and "id" not in request:
            continue  # The fake never has a long-running turn.
        if method != state:
            write(id=request["id"], error={"code": -32601, "message": "unexpected fixture method"})
            return 1
        if method == "initialize":
            result = {"protocolVersion": 1, "agentCapabilities": {"loadSession": False}}
            state = "session/new"
        elif method == "session/new":
            negotiated_cwd = params["cwd"]
            result = {"sessionId": session}
            state = "session/prompt"
        else:
            if params["sessionId"] != session or any(p["type"] != "text" for p in params["prompt"]):
                return 1
            text = "".join(p["text"] for p in params["prompt"])
            # Use the prompt as received and report both independent cwd observations.
            reply = f"ACP-SMOKE-ACK {text}\nprocess-cwd={os.getcwd()}\nsession-cwd={negotiated_cwd}"
            write(method="session/update", params={"sessionId": session, "update": {
                "sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": reply},
            }})
            result = {"stopReason": "end_turn"}
            state = "finished"
        write(id=request["id"], result=result)
    return 0


if __name__ == "__main__":
    sys.exit(main())
