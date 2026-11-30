#!/usr/bin/env python3
"""Private one-turn ACP stdio fixture. --workbench exercises observations and a form.

Default interactive-smoke.py behavior is unchanged. No tools or network.
"""

import json
import os
import sys


def write(**fields):
    print(json.dumps({"jsonrpc": "2.0", **fields}), flush=True)


def main():
    session = "scripted-acp-smoke"
    workbench = "--workbench" in sys.argv[1:]
    ask = False
    question_id = "scripted-question"
    prompt_id = None
    state = "initialize"

    def update(kind, **fields):
        write(method="session/update", params={"sessionId": session, "update": {"sessionUpdate": kind, **fields}})

    for line in sys.stdin:
        request = json.loads(line)
        if workbench and "method" not in request and request.get("id") == question_id:
            if state == "question":
                decision = request.get("result", {})
                action = decision.get("action")
                if action not in ("accept", "decline", "cancel") or (
                    action == "accept" and decision.get("content") not in ({"detail": "brief"}, {"detail": "full"})
                ):
                    return 1
                write(id=prompt_id, result={"stopReason": "end_turn"})
                state = "finished"
            continue
        method, params = request["method"], request["params"]
        if method == "session/cancel" and "id" not in request:
            if state == "question":
                write(id=prompt_id, result={"stopReason": "cancelled"})
                state = "finished"
            continue
        if method != state:
            write(id=request["id"], error={"code": -32601, "message": "unexpected fixture method"})
            return 1
        if method == "initialize":
            if workbench:
                caps = params.get("clientCapabilities") or {}
                elicitation = caps.get("elicitation") or {}
                ask = isinstance(elicitation.get("form"), dict)
            result = {"protocolVersion": 1, "agentCapabilities": {"loadSession": False}}
            state = "session/new"
        elif method == "session/new":
            negotiated_cwd = params["cwd"]
            if workbench:
                # Send the catalog before the reply to cover the startup race.
                update("available_commands_update", availableCommands=[{
                    "name": "explain", "description": "Explain a topic", "input": {"hint": "<topic>"},
                }])
                update("session_info_update", title="Scripted ACP workbench")
            result = {"sessionId": session}
            state = "session/prompt"
        else:
            if params["sessionId"] != session or any(p["type"] != "text" for p in params["prompt"]):
                return 1
            text = "".join(p["text"] for p in params["prompt"])
            # Use the prompt as received and report both independent cwd observations.
            reply = f"ACP-SMOKE-ACK {text}\nprocess-cwd={os.getcwd()}\nsession-cwd={negotiated_cwd}"
            update("agent_message_chunk", content={"type": "text", "text": reply})
            if workbench:
                update("plan", entries=[
                    {"content": "Read the prompt", "priority": "high", "status": "completed"},
                    {"content": "Explain the topic", "priority": "medium", "status": "in_progress"},
                ])
                update("usage_update", used=80, size=100)
            if ask:
                prompt_id = request["id"]
                state = "question"
                write(id=question_id, method="elicitation/create", params={
                    "mode": "form", "sessionId": session, "message": "How much detail?",
                    "requestedSchema": {
                        "type": "object", "required": ["detail"],
                        "properties": {"detail": {"type": "string", "enum": ["brief", "full"]}},
                    },
                })
                continue
            result = {"stopReason": "end_turn"}
            state = "finished"
        write(id=request["id"], result=result)
    return 0


if __name__ == "__main__":
    sys.exit(main())
