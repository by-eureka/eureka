"""Search the same Lean project through direct, relative and aliased paths."""
import json
import os
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import AsyncMock, Mock, patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from local import local_search


class ProjectSearch(unittest.IsolatedAsyncioTestCase):
    async def test_root_alias_and_relative_path_return_the_same_ranked_declarations(self):
        with TemporaryDirectory() as tmp:
            base = Path(tmp).resolve()
            project = base / "Project"
            library = project / ".lake/packages/library"
            library.mkdir(parents=True)
            (library / "Extra.lean").write_text("namespace Lib\ntheorem item : True := by trivial\nend Lib\n")
            (project / "Main.lean").write_text(
                "namespace App\nsection\ndef item := 1\nend\nend App\ndef item_longer := 2\n"
            )
            alias = base / "current"
            alias.symlink_to(project, target_is_directory=True)
            for root in (project, alias, Path(os.path.relpath(project))):
                with self.subTest(root=root):
                    result = await local_search(root, "item", 2)
                    self.assertEqual([(x["name"], x["file"], x["line"]) for x in result["items"]],
                                     [("App.item", "Main.lean", 3), ("Lib.item", ".lake/packages/library/Extra.lean", 2)])
                    self.assertTrue(result["truncated"])
                    exact = await local_search(root, "LIB.ITEM", 3)
                    self.assertEqual([x["name"] for x in exact["items"]], ["Lib.item"])
                    self.assertFalse(exact["truncated"])

    async def test_search_limit_stops_collection_and_the_next_query_still_works(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            (root / "Many.lean").write_text("".join(f"def item_{i} := {i}\n" for i in range(2500)))
            result = await local_search(root, "item_", 3)
            self.assertTrue(result["truncated"])
            self.assertEqual(len(result["items"]), 3)
            final = await local_search(root, "item_2499", 1)
            self.assertEqual([x["name"] for x in final["items"]], ["item_2499"])

    async def test_unavailable_search_executable_surfaces_as_an_error(self):
        with TemporaryDirectory() as tmp, patch.dict(os.environ, PATH=tmp):
            with self.assertRaises(FileNotFoundError):
                await local_search(Path(tmp), "item", 2)

    async def test_discard_irrelevant_search_records_and_report_process_failure(self):
        with TemporaryDirectory() as tmp:
            base = Path(tmp).resolve()
            root = base / "selected"
            root.mkdir()
            process = Mock(returncode=0)
            def record(path, text):
                data = {"lines": {"text": text}, "path": {"text": str(path)}, "line_number": 1}
                return json.dumps({"type": "match", "data": data}).encode() + b"\n"
            process.stdout.readline = AsyncMock(side_effect=[
                record("Draft.lean", "DEF item := 1"), record(base / "other" / "Main.lean", "def item := 1"), b"", b""])
            process.wait = AsyncMock(return_value=0)
            with patch("local.asyncio.create_subprocess_exec", new_callable=AsyncMock, return_value=process):
                result = await local_search(root, "item", 1)
                self.assertEqual(result["items"], [])
                process.wait.return_value = 2
                with self.assertRaisesRegex(RuntimeError, "search failed"):
                    await local_search(root, "item", 1)
