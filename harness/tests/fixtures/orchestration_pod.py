#!/usr/bin/env python3
"""A disposable file-backed pod and scripted MCP peer for controller tests."""
import json
from pathlib import Path
import shutil
import sys
import time

operation, raw_state, *args = sys.argv[1:]
state = Path(raw_state)
work = state / "work"
controls = state.parents[1]


def enabled(flag):
    return (controls / flag).is_file()


def peer(extra):
    tools = ([("inspect", True), ("modify", False)] if extra else [("lean_sync", True)])
    for line in sys.stdin:
        request = json.loads(line)
        if "id" not in request:
            continue
        method = request["method"]
        if method == "initialize":
            result = {"protocolVersion": request["params"]["protocolVersion"], "capabilities": {"tools": {}},
                      "serverInfo": {"name": "orchestration-fixture", "version": "1"}}
        elif method == "tools/list":
            result = {"tools": [{"name": name, "inputSchema": {"type": "object"},
                                 "annotations": {"readOnlyHint": read_only}} for name, read_only in tools]}
        elif method == "tools/call":
            name = request["params"]["name"]
            if name == "lean_sync":
                whole_seed = "diagnostic_scope" in request["params"]["arguments"]
                if enabled("stall-seed" if whole_seed else "stall-start"):
                    (controls / "stalled").touch()
                    continue
                if enabled("changed-during-review"):
                    (work / "Helper.lean").write_text("changed by the workspace\n")
                if enabled("sync-error"):
                    result = {"isError": True, "content": [{"type": "text", "text": "workspace unavailable"}]}
                elif enabled("invalid-sync"):
                    result = {"content": [{"type": "text", "text": "invalid sync response"}]}
                else:
                    result = {"content": [], "structuredContent": {
                        "readiness": {"save_ready": not enabled("unready-seed")},
                        "diagnostics": {"counts": {"error": int(enabled("bad-seed"))}}}}
            elif name == "lean_drop_workspace":
                (controls / "reset").touch()
                result = {"content": [], "structuredContent": {"dropped": True}}
            elif extra and name in ("inspect", "modify"):
                result = {"content": [{"type": "text", "text": name}]}
            else:
                raise ValueError(name)
        else:
            raise ValueError(method)
        print(json.dumps({"jsonrpc": "2.0", "id": request["id"], "result": result}), flush=True)


if operation == "create":
    state.mkdir(parents=True)
    if enabled("fail-create"):
        sys.exit("fixture refused startup")
    shutil.copytree(args[0], work)
    (state / "pod.json").write_text("{}")
    if enabled("fail-receipt"):
        (state.parent / "result.tmp").write_text("existing receipt writer")
    print("fixture-" + state.parent.name)
elif operation == "exec":
    if args[0] in ("/opt/lean/bin/lean-beam-mcp", "extra-test-peer"):
        peer(args[0] == "extra-test-peer")
    elif args[0] == "timeout" and args[4:6] == ["lake", "build"]:
        (state / "build.json").write_text(json.dumps(args[6:]))
    else:
        sys.exit("unexpected fixture command " + repr(args))
elif operation == "read":
    if enabled("fail-capture") and args[0] == "Helper.lean":
        sys.exit("cannot collect Helper.lean")
    if enabled("pause-capture"):
        (controls / "capture-started").touch()
        until = time.monotonic() + 15
        while not enabled("resume-capture"):
            if time.monotonic() >= until:
                sys.exit("fixture capture was not released")
            time.sleep(0.01)
    if enabled("invalid-" + args[0]):
        sys.stdout.buffer.write(b"\xffbroken source")
    else:
        sys.stdout.buffer.write((work / args[0]).read_bytes())
elif operation == "write":
    (work / args[0]).write_bytes(sys.stdin.buffer.read())
elif operation == "delete":
    if enabled("fail-delete"):
        sys.exit("pod remains in service")
    if enabled("defer-delete") and not (state / "delete-retried").exists():
        (state / "delete-retried").touch()
        sys.exit("cleanup deferred once")
    shutil.rmtree(work)
    (state / "deleted").touch()
else:
    sys.exit("unexpected fixture operation " + operation)
