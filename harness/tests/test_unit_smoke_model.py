"""Check smoke verdicts, time limits and generated inputs without a provider."""
from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock, patch


ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / 'scripts/smoke-model.py'
CASES = runpy.run_path(str(SCRIPT))['CASES']


class ModelSmoke(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.run_dir = Path(temp.name) / 'results'
        self.packages = Path(temp.name) / 'packages'
        self.packages.mkdir()

    def run_cli(self, launch, key='DEEPSEEK_API_KEY'):
        argv = [str(SCRIPT), '--packages', str(self.packages), '--output', str(self.run_dir),
                '--template', str(ROOT / 'examples/core'), '--model', 'fixture']
        with patch.dict(os.environ, {key: 'test-only'} if key else {}, clear=True), patch.object(sys, 'argv', argv), \
             patch('subprocess.Popen', side_effect=launch), redirect_stdout(StringIO()), redirect_stderr(StringIO()):
            runpy.run_path(str(SCRIPT), run_name='__main__')

    def record_attempt(self, argv, verdict):
        store = Path(argv[argv.index('--store') + 1])
        template = Path(argv[argv.index('--template') + 1])
        self.assertEqual(store.parent, template.parent)
        self.assertIn('--logprobs=false', argv)
        self.assertNotIn('test-only', argv)
        self.assertEqual(Path(argv[argv.index('--packages') + 1]), self.packages.resolve())
        config = json.loads((template / 'config.json').read_text())
        challenge = (template / 'Proofs/Challenge.lean').read_text()
        self.assertEqual((template / 'Proofs/Solution.lean').read_text(), challenge)
        expected_source, expected_names = CASES[store.parent.name]
        self.assertEqual(challenge, expected_source)
        self.assertEqual(config['theorem_names'], expected_names)
        for name in config['theorem_names']:
            self.assertIn('theorem ' + name, challenge)
        attempt = store / 'pool-demo/attempts/0001'
        attempt.mkdir(parents=True)
        (attempt / 'result.json').write_text(json.dumps({'status': verdict}))

    def test_process_exit_and_verified_receipt_are_both_required(self):
        def launch(argv, **options):
            name = Path(argv[argv.index('--store') + 1]).parent.name
            self.record_attempt(argv, 'verified' if name == 'arithmetic' else 'rejected')
            return Mock(wait=Mock(return_value=2 if name == 'arithmetic' else 0))
        with self.assertRaises(SystemExit) as error:
            self.run_cli(launch, key='OPENAI_API_KEY')
        self.assertEqual(error.exception.code, 1)
        rows = json.loads((self.run_dir / 'results.json').read_text())
        self.assertEqual([(row['case'], row['exit_code'], row['verified']) for row in rows],
                         [('arithmetic', 2, False), ('mathlib', 0, False)])

    def test_timed_out_run_is_recorded_and_next_case_can_verify(self):
        first = Mock()
        first.wait.side_effect = [subprocess.TimeoutExpired('harness', 600), 0]
        def launch(argv, **options):
            self.record_attempt(argv, 'verified')
            return Mock(wait=Mock(return_value=0)) if (self.run_dir / 'mathlib').exists() else first
        with self.assertRaises(SystemExit):
            self.run_cli(launch)
        first.terminate.assert_called_once_with()
        first.kill.assert_not_called()
        rows = json.loads((self.run_dir / 'results.json').read_text())
        self.assertEqual([(r['exit_code'], r['verified']) for r in rows], [(124, False), (0, True)])

    def test_unresponsive_child_is_reaped(self):
        process = Mock()
        process.wait.side_effect = [subprocess.TimeoutExpired('harness', 600), subprocess.TimeoutExpired('harness', 60), -9]
        with self.assertRaisesRegex(RuntimeError, 'cleanup did not settle'):
            self.run_cli(lambda *args, **kwargs: process)
        process.terminate.assert_called_once_with()
        process.kill.assert_called_once_with()
        self.assertEqual(process.wait.call_count, 3)
        self.assertFalse((self.run_dir / 'mathlib').exists())

    def test_no_credentials_creates_no_run(self):
        with self.assertRaises(SystemExit) as error:
            self.run_cli(self.fail, key=None)
        self.assertEqual(error.exception.code, 2)
        self.assertFalse(self.run_dir.exists())

    def test_two_completed_cases_exit_successfully(self):
        def launch(argv, **options):
            self.record_attempt(argv, 'verified')
            return Mock(wait=Mock(return_value=0))
        self.run_cli(launch)
        rows = json.loads((self.run_dir / 'results.json').read_text())
        self.assertEqual([r['case'] for r in rows if r['verified']], ['arithmetic', 'mathlib'])
