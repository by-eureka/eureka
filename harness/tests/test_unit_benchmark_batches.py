"""Check generated PutnamBench and Verina inputs, provenance and failed retries."""
import hashlib
import json
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[2]
PUTNAM = ROOT / 'scripts/prepare-putnambench.py'
VERINA = ROOT / 'scripts/prepare-verina.py'


class BenchmarkBatches(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.ref = self.root / 'source'
        self.out = self.root / 'batch'
        self.ref.mkdir()

    def cli(self, script):
        with patch.object(sys, 'argv', [str(script), str(self.ref), str(self.out)]), \
             patch('subprocess.check_output', return_value='pinned\n') as git:
            runpy.run_path(str(script), run_name='__main__')
        git.assert_called_once_with(['git', 'rev-parse', 'HEAD'], cwd=self.ref.resolve(), text=True)

    def receipt(self, original):
        records = json.loads((self.out / 'problems.json').read_text())
        self.assertEqual(len(records), 1)
        record = records[0]
        self.assertEqual(record['source_revision'], 'pinned')
        self.assertEqual(record['source_sha256'], hashlib.sha256(original).hexdigest())
        template = Path(record['template'])
        self.assertEqual(template, self.out / 'templates' / record['key'])
        challenge = (template / 'Proofs/Challenge.lean').read_bytes()
        self.assertEqual((template / 'Proofs/Solution.lean').read_bytes(), challenge)
        self.assertEqual(record['input_sha256'], hashlib.sha256(challenge).hexdigest())
        self.assertEqual(Path(record['prompt_file']), self.out/'prompts'/(record['key']+'.txt'))
        self.assertEqual(Path(record['run']), self.out/'problems'/record['key'])
        return record, challenge.decode(), json.loads((template / 'config.json').read_text())

    def test_putnam_keeps_answer_and_notice_and_can_retry_an_incomplete_checkout(self):
        src = self.ref / 'lean4/src'
        src.mkdir(parents=True)
        path = src / 'putnam_demo.lean'
        original = (b'import Mathlib\r\nnoncomputable abbrev solution : Nat := sorry\r\n--2\r\n'
                    b'theorem putnam_demo : solution = 2 := by sorry\r\n')
        path.write_bytes(original)
        with self.assertRaises(FileNotFoundError):
            self.cli(PUTNAM)
        self.assertFalse(self.out.exists())
        (src.parent / 'LICENSE').write_text('fixture notice')
        self.cli(PUTNAM)
        record, challenge, config = self.receipt(original)
        self.assertEqual(record['official_answers'], [{'name':'solution', 'value':'2'}])
        self.assertEqual(config['theorem_names'], ['putnam_demo'])
        self.assertIn('noncomputable abbrev solution : Nat := 2', challenge)
        self.assertEqual(challenge.count('sorry'), 1)
        self.assertEqual((self.out/'LICENSE').read_text(), 'fixture notice')
        with self.assertRaisesRegex(ValueError, 'already exists'):
            self.cli(PUTNAM)

    def test_putnam_requires_tasks_and_expected_import_header(self):
        with self.assertRaisesRegex(ValueError, 'No PutnamBench'):
            self.cli(PUTNAM)
        src = self.ref / 'lean4/src'
        src.mkdir(parents=True)
        (src/'putnam_demo.lean').write_text('import Lean\ntheorem putnam_demo : True := by sorry\n')
        with self.assertRaisesRegex(ValueError, 'unexpected import header'):
            self.cli(PUTNAM)
        self.assertFalse(self.out.exists())

    def verina_task(self):
        key = 'verina_basic_61'
        directory = self.ref / 'datasets/verina' / key
        directory.mkdir(parents=True)
        task = {'id':key, 'lean_file':'Demo.lean', 'description_file':'description', 'signature':{'name':'f'}}
        (directory/'task.json').write_text(json.dumps(task))
        original = ('axiom given : True\n-- !benchmark @start proof_aux\nlemma reference_hint : True := by trivial\n'
                    '-- !benchmark @end proof_aux\ntheorem f_spec_satisfied : True := by\n'
                    '  -- !benchmark @start proof\n  exact given\n  -- !benchmark @end proof\n').replace('\n','\r\n').encode()
        (directory/'Demo.lean').write_bytes(original)
        return directory, original

    def test_verina_publishes_stripped_proof_with_original_hash_and_description(self):
        directory, original = self.verina_task()
        with self.assertRaises(FileNotFoundError):
            self.cli(VERINA)
        self.assertFalse(self.out.exists())
        (directory/'description').write_text('Prove the fixture.')
        self.cli(VERINA)
        record, challenge, config = self.receipt(original)
        self.assertIn('Prove the fixture.', Path(record['prompt_file']).read_text())
        self.assertEqual(record['supplied_axioms'], ['given'])
        self.assertEqual(config['theorem_names'], ['f_spec_satisfied'])
        self.assertIn('given', config['permitted_axioms'])
        self.assertNotIn('reference_hint', challenge)
        self.assertNotIn('exact given', challenge)
        self.assertEqual(record['benchmark_input_sha256'], record['input_sha256'])
        with self.assertRaisesRegex(ValueError, 'already exists'):
            self.cli(VERINA)

    def test_verina_rejects_empty_or_mismatched_sources(self):
        with self.assertRaisesRegex(ValueError, 'No Verina'):
            self.cli(VERINA)
        directory, original = self.verina_task()
        (directory/'Demo.lean').write_bytes(original.replace(b'f_spec_satisfied', b'other'))
        with self.assertRaisesRegex(ValueError, 'task signature'):
            self.cli(VERINA)
        self.assertFalse(self.out.exists())
