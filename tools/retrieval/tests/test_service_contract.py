"""Drive the shipped MCP client and HTTP service with an isolated Loogle protocol fixture."""
import asyncio
import json
import os
from pathlib import Path
import re
import sys
from tempfile import TemporaryDirectory
import unittest

import httpx
from mcp import ClientSession, StdioServerParameters
from mcp.client.stdio import stdio_client


ROOT = Path(__file__).resolve().parents[1]


class RetrievalServiceContract(unittest.IsolatedAsyncioTestCase):
    async def test_project_snapshot_and_loogle_verdicts_survive_stdio_and_http(self):
        with TemporaryDirectory() as temp:
            project = Path(temp)
            (project / "lean-toolchain").write_text("leanprover/lean4:v4.35.0\n")
            manifest = project / "lake-manifest.json"
            def write_revision(revision):
                manifest.write_text(json.dumps({"packages": [{"name": "mathlib", "rev": revision}]}))
            write_revision("fixture-revision")
            (project / "Proof.lean").write_text("theorem local_proof : True := by trivial\n")
            lake = project / "lake"
            lake.write_text('#!/bin/sh\n[ "$1" = env ] || exit 1\nshift\nexec "$@"\n')
            lake.chmod(0o700)
            loogle = project / "fixture-loogle"
            loogle.write_text(f"""#!{sys.executable}
import json, sys
print("Loogle is ready.", flush=True)
for line in sys.stdin:
    query = line.strip()
    reply = {{"error": "unknown fixture query"}}
    if query in ("Nat.add_comm", "Nat.mul_comm"):
        reply = {{"hits": [{{"name": query, "type": "∀ a b, _", "module": "Init"}}]}}
    print(json.dumps(reply), flush=True)
""")
            loogle.chmod(0o700)
            process = await asyncio.create_subprocess_exec(
                sys.executable, str(ROOT / "service.py"), "--host", "127.0.0.1", "--port", "0",
                "--project", str(project), "--loogle", str(loogle), "--index", str(project / "fixture.idx"),
                env={**os.environ, "PATH": str(project) + os.pathsep + os.environ["PATH"]},
                stderr=asyncio.subprocess.PIPE,
            )
            try:
                async with asyncio.timeout(30):
                    async for line in process.stderr:
                        match = re.search(rb"Uvicorn running on (http://127\.0\.0\.1:\d+)", line)
                        if match:
                            endpoint = match[1].decode()
                            break
                    else:
                        self.fail(f"retrieval service quit before startup (exit {await process.wait()})")
                    async with httpx.AsyncClient(trust_env=False) as http:
                        health = await http.get(endpoint + "/health")
                        self.assertEqual(health.json()["snapshot"], {"lean_toolchain": "leanprover/lean4:v4.35.0",
                                                                    "mathlib_revision": "fixture-revision"})
                    params = StdioServerParameters(command=sys.executable, args=[
                        str(ROOT / "server.py"), "--endpoint", endpoint, "--project", str(project)])
                    async with stdio_client(params) as (reader, writer), ClientSession(reader, writer) as session:
                        await session.initialize()
                        found = await session.call_tool("lean_local_search", {"query": "local_proof"})
                        self.assertFalse(found.isError)
                        self.assertEqual(found.structuredContent["items"][0]["file"], "Proof.lean")
                        for query in ("Nat.add_comm", "unknown", "Nat.mul_comm"):
                            result = await session.call_tool("lean_loogle", {"query": query, "num_results": 1})
                            if query == "unknown":
                                self.assertTrue(result.isError)
                                self.assertIn("unknown fixture query", result.content[0].text)
                            else:
                                self.assertFalse(result.isError)
                                self.assertEqual(result.structuredContent["source"], "local-loogle")
                                self.assertEqual(result.structuredContent["items"], [
                                    {"name": query, "type": "∀ a b, _", "module": "Init"}])
                        write_revision("another-revision")
                        mismatch = await session.call_tool("lean_loogle", {"query": "Nat.add_comm"})
                        self.assertTrue(mismatch.isError)
                        self.assertIn("snapshot", mismatch.content[0].text)
            finally:
                if process.returncode is None:
                    process.terminate()
                    try:
                        await asyncio.wait_for(process.wait(), timeout=10)
                    except TimeoutError:
                        process.kill()
                        await process.wait()
