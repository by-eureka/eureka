"""A pod provisioned ahead of time is adopted by exactly one attempt, and only when it fits."""
import importlib.util
import json
import subprocess
import time
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import ANY, patch

source = Path(__file__).resolve().parents[2] / "scripts/tapis-pod.py"
spec = importlib.util.spec_from_file_location("tapis_pod_warm", source)
pods = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pods)

IMAGE = "debganguly/infinilean:test"


class WarmPodTests(unittest.TestCase):
    def setUp(self):
        self.dir = TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.pool = Path(self.dir.name) / "pool"
        self.root = Path(self.dir.name) / "template"
        self.root.mkdir()
        (self.root / "lean-toolchain").write_text("leanprover/lean4:v4.35.0\n")
        self.state = Path(self.dir.name) / "attempts/attempt-000001/tapis"

    def warm(self, name, **changes):
        folder = self.pool / "ready" / name
        folder.mkdir(parents=True)
        meta = {"pod_id": "eur" + name, "image": IMAGE, "memory": 8192, "cpus": 1000, "toolchain": "leanprover/lean4:v4.35.0",
                "compiler": "c" * 40, "expires": time.time() + 20000, **changes}
        (folder / "warm.json").write_text(json.dumps(meta))
        (folder / "pod.json").write_text(json.dumps({"id": meta["pod_id"], "description": "d", "image": IMAGE}))
        return folder

    def adopt(self, code=0):
        probe = subprocess.CompletedProcess(["ssh"], code, stdout=b"c" * 40 + b"\n")
        with patch.dict(pods.os.environ, {"EUREKA_WARM_PODS": str(self.pool), "TAPIS_TIME_TO_STOP": "3600"}), \
             patch.object(pods, "ssh", return_value=["ssh"]), patch.object(pods.subprocess, "run", return_value=probe), \
             patch.object(pods, "stage") as stage, patch.object(pods, "delete") as delete:
            return pods.adopt_warm(self.state, self.root, IMAGE, 8192, 1000), stage, delete

    def test_nothing_happens_without_a_pool(self):
        self.warm("a")
        with patch.dict(pods.os.environ), patch.object(pods, "stage") as stage:
            pods.os.environ.pop("EUREKA_WARM_PODS", None)
            self.assertFalse(pods.adopt_warm(self.state, self.root, IMAGE, 8192, 1000))
        stage.assert_not_called()
        self.assertTrue((self.pool / "ready/a").is_dir())

    def test_a_matching_pod_moves_to_the_attempt_and_is_staged(self):
        self.warm("a")
        adopted, stage, delete = self.adopt()
        self.assertTrue(adopted)
        self.assertFalse((self.pool / "ready/a").exists())
        self.assertEqual(json.loads((self.state / "pod.json").read_text())["id"], "eura")
        stage.assert_called_once_with(self.state, self.root, "eura", IMAGE, b"c" * 40, ANY, warm=True)
        delete.assert_not_called()

    def test_pods_that_do_not_fit_are_left_alone(self):
        self.warm("image", image="debganguly/infinilean:other")
        self.warm("small", memory=4096)
        self.warm("cpus", cpus=4000)
        self.warm("lean", toolchain="leanprover/lean4:v4.36.0")
        self.warm("old", expires=time.time() + 600)   # not enough life left for an attempt
        adopted, stage, _ = self.adopt()
        self.assertFalse(adopted)
        stage.assert_not_called()
        self.assertEqual(len(list((self.pool / "ready").iterdir())), 5)
        self.assertFalse(self.state.exists())

    def test_a_warm_pod_that_was_lost_is_deleted_and_a_fresh_one_is_made(self):
        self.warm("a")
        adopted, stage, delete = self.adopt(code=255)
        self.assertFalse(adopted)   # the caller goes on to create a fresh pod
        delete.assert_called_once()
        stage.assert_not_called()
        self.assertFalse(self.state.exists())
        self.assertTrue(self.state.with_name("tapis-warm-lost").is_dir())

    def test_two_attempts_cannot_adopt_the_same_pod(self):
        self.warm("a")
        first, _, _ = self.adopt()
        self.state = Path(self.dir.name) / "attempts/attempt-000002/tapis"
        second, stage, _ = self.adopt()
        self.assertEqual((first, second), (True, False))
        stage.assert_not_called()


if __name__ == "__main__":
    unittest.main()
