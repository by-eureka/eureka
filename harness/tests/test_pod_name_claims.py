"""Check that separate controller processes consume a cached pod name once."""
import multiprocessing
import os
from pathlib import Path
import runpy
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch


PODS = runpy.run_path(str(Path(__file__).resolve().parents[2] / "scripts/tapis-pod.py"))


def claim_names_in_process(cache_home, start, results, rounds):
    os.environ["XDG_CACHE_HOME"] = cache_home
    for _ in range(rounds):
        start.wait(timeout=15)
        results.put(PODS["claim_certified_name"]())


class ControllerCache(unittest.TestCase):
    def test_independent_controllers_consume_each_cached_name_once(self):
        # Use fresh interpreters so the test also checks the on-disk handoff.
        ctx = multiprocessing.get_context("spawn")
        count, rounds = 5, 8
        names = ["eur0000000000000001", "eur0000000000000002"]
        with TemporaryDirectory() as tmp, patch.dict(os.environ, {"XDG_CACHE_HOME": tmp}):
            start = ctx.Barrier(count + 1)
            results = ctx.Queue()
            workers = []
            try:
                for _ in range(count):
                    process = ctx.Process(target=claim_names_in_process, args=(tmp, start, results, rounds))
                    process.start()
                    workers.append(process)
                for _ in range(rounds):
                    for name in names:
                        (PODS["certified_names"]() / name).touch()
                    start.wait(timeout=15)
                    claimed = [results.get(timeout=15) for _ in workers]
                    self.assertCountEqual(claimed, names + [None] * (count - len(names)))
                for worker in workers:
                    worker.join(timeout=15)
                    self.assertEqual(worker.exitcode, 0)
            finally:
                for worker in workers:
                    if worker.is_alive():
                        worker.terminate()
                    worker.join(timeout=5)
                    worker.close()
                results.close()
                results.join_thread()
