"""Verify the registered search tools and the service lifecycle without external providers."""
import json
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import AsyncMock, patch

import httpx
from mcp.server.fastmcp.exceptions import ToolError

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
import backends
import server
import service


class RetrievalClients(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.project = Path(self.enterContext(TemporaryDirectory()))
        (self.project / "lean-toolchain").write_text("leanprover/lean4:v4.35.0\n")
        (self.project / "lake-manifest.json").write_text(json.dumps({"packages": [{"name": "mathlib", "rev": "recorded"}]}))
        self.snapshot = {"lean_toolchain": "leanprover/lean4:v4.35.0", "mathlib_revision": "recorded"}

    async def test_tools_send_the_caller_query_limit_and_snapshot_to_the_internal_service(self):
        requests = []
        def respond(request):
            self.assertEqual(str(request.url), "http://retrieval.test/search")
            body = json.loads(request.content)
            requests.append(body)
            return httpx.Response(200, json={"source": body["provider"], "items": []})
        client = httpx.AsyncClient(base_url="http://retrieval.test", transport=httpx.MockTransport(respond))
        with patch.object(server.httpx, "AsyncClient", return_value=client):
            app = server.create_server("http://retrieval.test", self.project)
        async with app.settings.lifespan(app):
            for tool, provider, count, version in [
                ("lean_loogle", "loogle", 8, "v4.28.0"), ("lean_leansearch", "leansearch", 5, "v4.28.0"),
                ("lean_leanfinder", "leanfinder", 3, "v4.24.0"), ("lean_hammer_premise", "hammer", 32, "v4.28.0")]:
                args = {"query": " addition "}
                if provider == "leanfinder":
                    args.update(num_results=count, version=version)
                with self.subTest(tool=tool):
                    _, result = await app.call_tool(tool, args)
                    self.assertEqual(result, {"source": provider, "items": []})
                    self.assertEqual(requests[-1], {"provider": provider, "query": "addition", "num_results": count,
                                                   "version": version, "snapshot": self.snapshot if provider == "loogle" else None})
            with patch.object(server, "local_search", new_callable=AsyncMock, return_value={"items": []}) as search:
                await app.call_tool("lean_local_search", {"query": "local_name"})
                search.assert_awaited_once_with(self.project, "local_name", 10)
        self.assertTrue(client.is_closed)

    async def test_service_errors_and_transport_failures_reach_the_tool_caller(self):
        outcomes = iter([httpx.Response(422, json={"error": "different snapshot"}), httpx.Response(503, json={}),
                         httpx.ConnectError("offline")])
        def reply(request):
            value = next(outcomes)
            if isinstance(value, Exception):
                raise value
            return value
        client = httpx.AsyncClient(base_url="http://retrieval.test", transport=httpx.MockTransport(reply))
        with patch.object(server.httpx, "AsyncClient", return_value=client):
            app = server.create_server("http://retrieval.test", self.project)
        async with app.settings.lifespan(app):
            for reason in ("different snapshot", "Retrieval service failed", "offline"):
                with self.subTest(reason=reason), self.assertRaisesRegex(ToolError, reason):
                    await app.call_tool("lean_leansearch", {"query": "addition"})

    async def test_service_starts_one_index_and_releases_both_clients_after_startup_failure_or_shutdown(self):
        for failure in (False, True):
            index = AsyncMock()
            client = AsyncMock()
            if failure:
                index.start.side_effect = OSError("index missing")
            with self.subTest(failure=failure), patch.object(backends, "Loogle", return_value=index) as loogle, \
                    patch.object(httpx, "AsyncClient", return_value=client), patch.object(service.uvicorn, "run") as serve, \
                    patch.object(sys, "argv", ["service.py", "--project", str(self.project), "--host", "127.0.0.1", "--port", "9191"]):
                runpy.run_path(str(ROOT / "service.py"), run_name="__main__")
                app = serve.call_args.args[0]
                self.assertEqual((serve.call_args.kwargs["host"], serve.call_args.kwargs["port"]), ("127.0.0.1", 9191))
                self.assertEqual(loogle.call_args.args[0], self.project)
                if failure:
                    with self.assertRaisesRegex(OSError, "index missing"):
                        async with app.router.lifespan_context(app):
                            self.fail("startup unexpectedly succeeded")
                else:
                    async with app.router.lifespan_context(app):
                        index.start.assert_awaited_once()
                        index.close.assert_not_awaited()
                index.close.assert_awaited_once()
                client.aclose.assert_awaited_once()

    def test_stdio_entry_point_reads_the_selected_project_and_endpoint(self):
        with patch.object(sys, "argv", ["server.py", "--project", str(self.project), "--endpoint", "http://retrieval.test"]), \
                patch("mcp.server.fastmcp.FastMCP.run") as run:
            runpy.run_path(str(ROOT / "server.py"), run_name="__main__")
        run.assert_called_once()
