"""Exercise the installed binaries after scripts/build.sh --detector."""
import json
import mmap
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
BIN = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "harness/target")) / "debug"
HARNESS = BIN / "harness"
DETECTOR = BIN / "eureka-detector"


class DetectorBoundary(unittest.TestCase):
    def test_probes_only_ship_in_detector(self):
        probes = [p.read_bytes() for p in (ROOT / "detector/probes").rglob("*.lean")]
        self.assertTrue(probes)
        for exe, expected in [(HARNESS, False), (DETECTOR, True)]:
            with exe.open("rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as binary:
                for probe in probes:
                    self.assertEqual(binary.find(probe) >= 0, expected, exe.name)

    def test_coordinator_works_without_detector(self):
        with tempfile.TemporaryDirectory() as directory:
            plan = Path(directory) / "plan.json"
            env = {**os.environ, "EUREKA_DETECTOR": str(Path(directory) / "missing")}
            subprocess.run([HARNESS, "swarm", "plan", "--repo", ROOT, "--revision", "HEAD",
                            "--prefix", "examples/core", "--extension", "lean", "--output", plan],
                           env=env, capture_output=True, check=True)
            self.assertTrue(json.loads(plan.read_bytes())["tasks"])
            result = subprocess.run([HARNESS, "swarm", "speculate", "--repo", ROOT, "--plan", plan, "--task", "file-00001",
                                     "--packages", directory, "--output", Path(directory) / "draft"],
                                    env=env, capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("cannot locate detector", result.stderr)


if __name__ == "__main__":
    unittest.main()
