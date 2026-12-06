"""Check that JSON, plain text, terminal snapshots and live views agree on proof status."""
from contextlib import redirect_stderr, redirect_stdout
from importlib.util import find_spec
from io import StringIO
import json
import os
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch


SCRIPT = Path(__file__).resolve().parents[1] / 'trace_report.py'
reporter = runpy.run_path(str(SCRIPT))
HAS_RICH = find_spec('rich') is not None


class Terminal(StringIO):
    def isatty(self):
        return True


class TraceOutput(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.trace = self.root / 'one/trace.jsonl'
        self.trace.parent.mkdir()
        self.missing = self.root / 'second' / 'other.jsonl'
        self.append('run_end', attempt='harness', usage={'input_tokens': 1100, 'output_tokens': 17})
        self.append('attempt_start', label='[blue]lead', artifacts='run/lead')
        self.append('model', turn=1, incomplete=True, usage={'input_tokens': 1100, 'cached_input_tokens': 1000, 'output_tokens': 17})
        self.append('tool', name='lean_sync', output='ERROR: missing module')
        self.append('request_retry', reason='x' * 180)
        self.append('verification_start')

    def append(self, kind, **fields):
        row = {'attempt': 'attempt-001', 'ts_ms': 1000, 'event': kind, **fields}
        with self.trace.open('a') as stream:
            stream.write(json.dumps(row) + '\n')

    def cli(self, *options, terminal=False):
        output = Terminal() if terminal else StringIO()
        with patch.object(sys, 'argv', [str(SCRIPT), str(self.trace), *options]), redirect_stdout(output):
            runpy.run_path(str(SCRIPT), run_name='__main__')
        return output.getvalue()

    def test_receipts_and_retries_agree_across_snapshots(self):
        report = reporter['summarize'](self.trace)
        row, = report['attempts']
        self.assertEqual(report['retries'], {'x' * 160: 1})
        self.assertEqual((row['status'], row['active']), ('verifying', 'Lean verifier'))
        self.assertEqual((row['turns'], row['input'], row['cached'], row['output']), (1, 1100, 1000, 17))
        self.assertEqual((row['errors'], row['incomplete'], row['tool_calls']), (1, 1, 1))
        self.assertIn('waiting on Lean verifier', self.cli())
        self.append('attempt_end', status='verified', candidate='run/candidate.lean', termination='submitted')
        self.append('future_event', attempt='attempt-002')
        self.append('attempt_end', attempt='attempt-002', verdict='rejected')
        output = self.cli(str(self.missing))
        for value in ('[blue]lead', 'verified', 'tokens=1100/1000/17', 'candidate: run/candidate.lean', 'cannot read trace', 'retries: 1'):
            self.assertIn(value, output)
        first, second = json.loads(self.cli(str(self.missing), '--json'))
        self.assertEqual([(row['id'], row['status']) for row in first['attempts']], [('attempt-001', 'verified'), ('attempt-002', 'rejected')])
        self.assertEqual(first['attempts'][0]['termination'], 'submitted')
        self.assertIn('error', second)

    def test_cli_rejects_invalid_refresh_modes_with_a_reason(self):
        for flags, reason in ((['--interval', 'nan'], 'positive finite'), (['--interval', '0'], 'positive finite'),
                              (['--live'], 'needs a terminal')):
            with self.subTest(flags=flags), redirect_stderr(StringIO()) as errors, self.assertRaises(SystemExit) as error:
                self.cli(*flags)
            self.assertEqual(error.exception.code, 2)
            self.assertIn(reason, errors.getvalue())
        with patch.dict(os.environ, {'TERM':'dumb'}), redirect_stderr(StringIO()) as errors, self.assertRaises(SystemExit):
            self.cli('--live', terminal=True)
        self.assertIn('needs a terminal', errors.getvalue())

    def test_optional_dashboard_dependency_falls_back_for_a_plain_snapshot(self):
        with patch.dict(sys.modules, {'rich.console':None}):
            self.assertIn('waiting on Lean verifier', self.cli(terminal=True))
            for options in (['--live'], ['--color', 'always']):
                with self.subTest(options=options), redirect_stderr(StringIO()) as errors, \
                     patch.dict(os.environ, {'TERM':'xterm'}), self.assertRaises(SystemExit):
                    self.cli(*options, terminal=True)
                self.assertIn('install the dashboard dependency', errors.getvalue())

    @unittest.skipUnless(HAS_RICH, 'install harness/requirements.txt for terminal rendering')
    def test_wide_and_narrow_views_render_literal_labels_and_count_verified_runs(self):
        from rich.console import Console
        self.append('attempt_end', status='verified')
        self.append('attempt_end', attempt='attempt-002', status='verified')
        reports = [reporter['summarize'](p) for p in (self.trace, self.missing)]
        for width in (92, 160):
            with self.subTest(width=width):
                stream = StringIO()
                console = Console(file=stream, width=width, color_system=None)
                console.print(reporter['dashboard'](reports, width))
                rendered = stream.getvalue()
                for text in ('[blue]lead', '1/2 verified', '2 agents', '1 tool errors', '1 retries', 'awaiting trace'):
                    self.assertIn(text, rendered)
                self.assertEqual('1,100 / 1,000 / 17' in rendered, width == 160)
        with patch.dict(os.environ, {'COLUMNS':'160', 'TERM':'xterm'}, clear=True):
            self.assertIn('\x1b[', self.cli('--color', 'always'))
            self.assertNotIn('\x1b[', self.cli('--color', 'never', terminal=True))

    @unittest.skipUnless(HAS_RICH, 'install harness/requirements.txt for the live terminal')
    def test_live_refresh_reads_the_completed_proof_and_restores_the_terminal(self):
        def ticks():
            # Append after the initial read and allow one real Rich refresh.
            self.append('attempt_end', status='verified', candidate='winner.lean')
            yield
            raise KeyboardInterrupt
        with patch.dict(os.environ, {'TERM':'xterm', 'COLUMNS':'140', 'NO_COLOR':'1'}, clear=True), \
             patch('time.sleep', side_effect=ticks()) as pause:
            output = self.cli('--live', '--interval', '0.25', terminal=True)
        self.assertIn('1/1 verified', output)
        self.assertIn('Monitor stopped', output)
        self.assertEqual([call.args for call in pause.call_args_list], [(0.25,), (0.25,)])
