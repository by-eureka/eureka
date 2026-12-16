#!/usr/bin/env python3
"""A local Responses API stand-in for a plumbing dry run. No external calls.

Research leads read Problem.tex, run one Lean #eval, then either write a proof
(for the even-square problem) or claim nothing. Referees read the write-up and
accept it. Every request is appended to requests.jsonl for inspection.
"""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import sys

LOG = Path(sys.argv[2])
PROOF = r'''% claim: proved
\noindent\textbf{Outline.} Write an even integer as $n = 2k$ and expand.

\begin{proof}
Let $n$ be even, so $n = 2k$ for some integer $k$. Then $n^2 = 4k^2$, which is divisible by $4$.
\end{proof}

\noindent\textbf{Lean-checked computation.} \texttt{(List.range 10).map (fun k => (2*k)\^{}2 \% 4)} evaluates to ten zeros.

\begin{thebibliography}{9}
\end{thebibliography}
'''


def call(name, args, n):
    return {"type": "function_call", "call_id": f"c{n}", "name": name, "arguments": json.dumps(args), "status": "completed"}


def reply(body):
    instructions = body["instructions"]
    items = body["input"]
    outputs = [i for i in items if i.get("type") == "function_call_output"]
    seen = json.dumps(items)
    n = len(outputs)
    if "with the research workflow" in instructions:
        if n == 0:
            return [call("read_file", {"path": "Problem.tex"}, n)]
        if n == 1:
            return [call("lean_check", {"text": "#eval (List.range 10).map (fun k => (2*k)^2 % 4)"}, n)]
        even = "even square" in seen
        if n == 2:
            return [call("write_file", {"path": "Writeup.tex", "content": PROOF if even else "% claim: none\n"}, n)]
        return [call("finish_report", {"note": "direct expansion" if even else "no reliable idea"}, n)]
    if n == 0:
        return [call("read_file", {"path": "Writeup.tex"}, n)]
    return [call("finish_report", {"note": "VERDICT: accept\nThe proof covers every even integer and the statement matches."}, n)]


class Handler(BaseHTTPRequestHandler):
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        with LOG.open("a") as log:
            log.write(json.dumps({"instructions": body["instructions"][:120], "input": body["input"]}) + "\n")
        events = "".join(f"data: {json.dumps({'type': 'response.output_item.done', 'item': item})}\n\n" for item in reply(body))
        events += "data: " + json.dumps({"type": "response.completed", "response": {"usage": {"input_tokens": 1, "output_tokens": 1}}}) + "\n\n"
        data = events.encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *args):
        pass


ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Handler).serve_forever()
