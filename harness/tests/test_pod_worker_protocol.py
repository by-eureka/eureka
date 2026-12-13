"""Run the worker command transport in a disposable Linux child process."""
import base64
from io import BytesIO
import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
from tempfile import TemporaryDirectory
import unittest


SCRIPT = Path(__file__).resolve().parents[1] / 'deploy/tapis/pod.py'


@unittest.skipUnless(sys.platform.startswith('linux'), 'the production pod runs on Linux')
class PodProtocol(unittest.TestCase):
    def test_staged_project_survives_write_read_and_child_execution(self):
        with TemporaryDirectory() as tmp:
            # Only the mounted workspace changes. command() applies the actual
            # Linux filter, clears the session environment and launches tools.
            worker = ('import runpy, sys; from pathlib import Path; '
                      'command = runpy.run_path(sys.argv[1])["command"]; '
                      'command.__globals__["WORK"] = Path(sys.argv[2]); command()')
            def invoke(args, stdin=b''):
                encoded = base64.b64encode(json.dumps(args).encode()).decode()
                env = dict(os.environ, SSH_ORIGINAL_COMMAND=encoded, SESSION_FIXTURE='parent')
                result = subprocess.run([sys.executable, '-c', worker, str(SCRIPT), tmp], input=stdin,
                                        capture_output=True, env=env, timeout=15)
                self.assertEqual(result.returncode, 0, result.stderr)
                return result.stdout

            project = BytesIO()
            original = b'theorem demo : True := by sorry\n'
            with tarfile.open(fileobj=project, mode='w') as archive:
                entry = tarfile.TarInfo('Proofs/Solution.lean')
                entry.size = len(original)
                archive.addfile(entry, BytesIO(original))
            invoke(['stage'], project.getvalue())
            self.assertEqual(invoke(['read', 'Proofs/Solution.lean']), original)
            replacement = b'theorem demo : True := by trivial\n'
            invoke(['write', 'Proofs/Solution.lean'], replacement)
            self.assertEqual(invoke(['read', 'Proofs/Solution.lean']), replacement)
            tool = ('import json,os; from pathlib import Path; '
                    'print(json.dumps([Path("Proofs/Solution.lean").read_text(), '
                    'os.environ["BEAM_SESSION_ROOT"], os.getenv("SESSION_FIXTURE")]))')
            self.assertEqual(json.loads(invoke(['exec', sys.executable, '-c', tool])),
                             [replacement.decode(), '/work/.beam', None])

    def test_entrypoint_reports_invalid_mode_and_missing_configuration(self):
        for args, error in (([], None), (['command'], 'SSH_ORIGINAL_COMMAND')):
            with self.subTest(args=args):
                result = subprocess.run([sys.executable, str(SCRIPT), *args], capture_output=True,
                                        env={k: v for k, v in os.environ.items() if k != 'SSH_ORIGINAL_COMMAND'}, timeout=10)
                if error:
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn(error, result.stderr.decode())
                else:
                    self.assertEqual(result.returncode, 2)
