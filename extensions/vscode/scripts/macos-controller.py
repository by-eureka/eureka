"""Supervise one controller over a private Lima SSH stdin pipe."""
import json
import os
import selectors
import signal
import subprocess
import sys

stopping = False

def request_stop(_signal, _frame):
    global stopping
    stopping = True

for sig in (signal.SIGHUP, signal.SIGTERM, signal.SIGINT):
    signal.signal(sig, request_stop)

# Use unbuffered stdin: an EOF (including VS Code crashing) requests a graceful stop.
request = json.loads(sys.stdin.buffer.readline())
env = os.environ.copy()
env["PATH"] = os.path.expanduser("~/.elan/bin") + ":" + env["PATH"]
env["NO_PROXY"] = env["no_proxy"] = "localhost,127.0.0.1,::1,[::1]"
if request.get("key"):
    env["DEEPSEEK_API_KEY"] = request["key"]
child = subprocess.Popen([request["executable"], *request["args"]], cwd=request["cwd"],
                         env=env, stdin=subprocess.DEVNULL, start_new_session=True)
with selectors.DefaultSelector() as selector:
    selector.register(sys.stdin, selectors.EVENT_READ)
    while child.poll() is None:
        if stopping or selector.select(timeout=0.25):
            child.terminate()
            break
sys.exit(child.wait())
