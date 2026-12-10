"""Scripted ACP v1 agent for VT Code's external ACP process tests.

Speaks newline-delimited JSON-RPC on stdio. One prompt turn streams a text
chunk, an unknown future update, a tool call, then asks permission with a
string request id. An allowed call completes; a rejected or cancelled call
fails. A `session/cancel` while permission is pending ends the turn with
`stopReason: cancelled`. The initialize reply lists the agent's environment
variable names (never values) under `_meta` so tests can audit the scrub.

Environment switches (all optional):
- FAKE_ACP_PROTOCOL_VERSION: protocol version to answer `initialize` with.
- FAKE_ACP_CAPS: comma list of `resume` and/or `load` to advertise.
- FAKE_ACP_REQUIRE_AUTH=1: `session/new` fails with -32000 (auth required).
- FAKE_ACP_MODEL_OPTION=1: `session/new` advertises a `model` select config
  option (current `fake-default`); `session/set_config_option` records
  `<configId>=<value>` to FAKE_ACP_APPLIED_MODEL_FILE and echoes the option
  with the new current value.
- FAKE_ACP_TAIL_CHUNKS=N: end the turn with N one-character chunks written in
  the same stdout write as the prompt reply, racing the reply past them.
- FAKE_ACP_IGNORE_CANCEL=1: after the permission answer, never finish the
  turn, as an agent that does not stop on `session/cancel`.
- FAKE_ACP_LOAD_HANG=1: never answer `session/load`.
- FAKE_ACP_INIT_HANG=1: never answer `initialize`.
- FAKE_ACP_PID_FILE: path the agent writes its process id to at start.
- FAKE_ACP_FS: JSON list of client filesystem calls the prompt makes instead
  of the tool/permission script, e.g. [{"method": "fs/read_text_file",
  "path": "notes.txt", "line": 2}]. Relative paths are joined to the session
  cwd as-is (so `..` survives). Each outcome is streamed as one line of the
  reply: `<method> ok <content>`, `<method> error <code>`, or
  `<method> unadvertised` when the client did not advertise the capability.
Only `fake-session-1` can be resumed or loaded; loading replays one message.
"""
import json
import os
import sys
import threading

lock = threading.Lock()
pending = {}
cancelled = threading.Event()
state = {"cwd": "", "fs": {}, "calls": 0}


def send(message):
    message["jsonrpc"] = "2.0"
    with lock:
        sys.stdout.write(json.dumps(message) + "\n")
        sys.stdout.flush()


def model_option(current):
    return {
        "id": "model",
        "name": "Model",
        "category": "model",
        "type": "select",
        "currentValue": current,
        "options": [
            {"value": "fake-default", "name": "Default"},
            {"value": "fake-model", "name": "Fake Model"},
        ],
    }


def update(session_id, body):
    send({"method": "session/update", "params": {"sessionId": session_id, "update": body}})


def ask_permission(session_id):
    waiter = threading.Event()
    pending["perm-1"] = {"event": waiter}
    send({
        "id": "perm-1",
        "method": "session/request_permission",
        "params": {
            "sessionId": session_id,
            "toolCall": {"toolCallId": "call-1", "title": "touch notes.txt", "kind": "edit", "status": "pending"},
            "options": [
                {"optionId": "allow", "name": "Allow", "kind": "allow_once"},
                {"optionId": "deny", "name": "Deny", "kind": "reject_once"},
            ],
        },
    })
    waiter.wait(30)
    return pending.pop("perm-1").get("result")


def call_client(method, params):
    state["calls"] += 1
    call_id = "client-%d" % state["calls"]
    waiter = threading.Event()
    pending[call_id] = {"event": waiter}
    send({"id": call_id, "method": method, "params": params})
    waiter.wait(30)
    return pending.pop(call_id)


def run_fs_script(request_id, session_id, script):
    capability = {"fs/read_text_file": "readTextFile", "fs/write_text_file": "writeTextFile"}
    for op in script:
        method = op.pop("method")
        if not state["fs"].get(capability[method]):
            line = method + " unadvertised"
        else:
            op["path"] = os.path.join(state["cwd"], op["path"])
            op["sessionId"] = session_id
            reply = call_client(method, op)
            if reply.get("error") is not None:
                line = "%s error %d" % (method, reply["error"]["code"])
            else:
                line = "%s ok %s" % (method, (reply.get("result") or {}).get("content", ""))
        update(session_id, {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": line + "\n"}})
    send({"id": request_id, "result": {"stopReason": "end_turn"}})


def run_prompt(request_id, params):
    session_id = params["sessionId"]
    cancelled.clear()
    script = os.environ.get("FAKE_ACP_FS")
    if script:
        run_fs_script(request_id, session_id, json.loads(script))
        return
    update(session_id, {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "Working"}})
    update(session_id, {"sessionUpdate": "future_widget", "payload": {"x": 1}})
    update(session_id, {
        "sessionUpdate": "tool_call", "toolCallId": "call-1", "title": "touch notes.txt",
        "kind": "edit", "status": "pending", "rawInput": {"path": "notes.txt"},
    })
    result = ask_permission(session_id) or {}
    if os.environ.get("FAKE_ACP_IGNORE_CANCEL") == "1":
        threading.Event().wait()
    outcome = result.get("outcome", {})
    allowed = outcome.get("outcome") == "selected" and outcome.get("optionId") == "allow"
    update(session_id, {
        "sessionUpdate": "tool_call_update", "toolCallId": "call-1",
        "status": "completed" if allowed else "failed",
        "content": [{"type": "content", "content": {"type": "text", "text": "created" if allowed else "denied"}}],
    })
    if cancelled.is_set():
        send({"id": request_id, "result": {"stopReason": "cancelled"}})
        return
    update(session_id, {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": " done"}})
    tail = int(os.environ.get("FAKE_ACP_TAIL_CHUNKS", "0"))
    if tail:
        chunk = {"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session_id, "update": {
            "sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "."}}}}
        reply = {"jsonrpc": "2.0", "id": request_id, "result": {"stopReason": "end_turn"}}
        with lock:
            sys.stdout.write("".join(json.dumps(chunk) + "\n" for _ in range(tail)) + json.dumps(reply) + "\n")
            sys.stdout.flush()
        return
    send({"id": request_id, "result": {"stopReason": "end_turn"}})


def handle(message):
    method = message.get("method")
    request_id = message.get("id")
    params = message.get("params") or {}
    if method is None:
        entry = pending.get(request_id)
        if entry is not None:
            entry["result"] = message.get("result")
            entry["error"] = message.get("error")
            entry["event"].set()
        return
    caps = set(filter(None, os.environ.get("FAKE_ACP_CAPS", "").split(",")))
    if method == "initialize" and os.environ.get("FAKE_ACP_INIT_HANG") == "1":
        return
    if method == "initialize":
        state["fs"] = (params.get("clientCapabilities") or {}).get("fs") or {}
        session_caps = {"close": {}}
        if "resume" in caps:
            session_caps["resume"] = {}
        send({"id": request_id, "result": {
            "protocolVersion": int(os.environ.get("FAKE_ACP_PROTOCOL_VERSION", "1")),
            "agentCapabilities": {"loadSession": "load" in caps, "sessionCapabilities": session_caps},
            "agentInfo": {"name": "fake-acp-agent", "version": "0.0.1"},
            "authMethods": [],
            "_meta": {"envNames": sorted(os.environ)},
        }})
    elif method == "session/new":
        state["cwd"] = params.get("cwd", "")
        if os.environ.get("FAKE_ACP_REQUIRE_AUTH") == "1":
            send({"id": request_id, "error": {"code": -32000, "message": "Authentication required"}})
        else:
            result = {"sessionId": "fake-session-1"}
            if os.environ.get("FAKE_ACP_MODEL_OPTION") == "1":
                result["configOptions"] = [model_option("fake-default")]
            send({"id": request_id, "result": result})
    elif method == "session/set_config_option":
        value = params.get("value")
        if isinstance(value, dict):
            value = value.get("value")
        config_id = params.get("configId", "")
        if os.environ.get("FAKE_ACP_APPLIED_MODEL_FILE"):
            with open(os.environ["FAKE_ACP_APPLIED_MODEL_FILE"], "w") as applied:
                applied.write(f"{config_id}={value}")
        send({"id": request_id, "result": {"configOptions": [model_option(str(value))]}})
    elif method in ("session/resume", "session/load"):
        if method == "session/load" and os.environ.get("FAKE_ACP_LOAD_HANG") == "1":
            return
        if params.get("sessionId") != "fake-session-1":
            send({"id": request_id, "error": {"code": -32002, "message": "session not found"}})
            return
        if method == "session/load":
            update("fake-session-1", {
                "sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "replayed"},
            })
        send({"id": request_id, "result": {}})
    elif method == "session/prompt":
        threading.Thread(target=run_prompt, args=(request_id, params), daemon=True).start()
    elif method == "session/cancel":
        cancelled.set()
    elif method == "session/close":
        send({"id": request_id, "result": {}})
    elif request_id is not None:
        send({"id": request_id, "error": {"code": -32601, "message": "unknown method " + method}})


if os.environ.get("FAKE_ACP_PID_FILE"):
    with open(os.environ["FAKE_ACP_PID_FILE"], "w") as pid_file:
        pid_file.write(str(os.getpid()))

for line in sys.stdin:
    line = line.strip()
    if line:
        handle(json.loads(line))
