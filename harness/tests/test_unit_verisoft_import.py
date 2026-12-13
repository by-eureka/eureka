"""Qualify VeriSoft project selection, archive filtering and multi-goal proof files."""
from contextlib import redirect_stderr
import io
import json
from pathlib import Path
import runpy
import sys
import tarfile
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import MagicMock, patch


ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / 'scripts/prepare-verisoftbench.py'
importer = runpy.run_path(str(SCRIPT))


class VeriSoftImport(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.destination = self.root / 'prepared'
        self.rows = [dict(id=i, lean_root='Core', rel_path='Lib/Goals.lean', thm_name=name, thm_stmt=f'theorem {name} : True',
                          ground_truth_proof=':= by trivial') for i, name in enumerate(('first', 'second'), 1)]
        self.lake = 'name = "demo"\n[[lean_lib]]\nname = "Lib"\n'
        self.files = {'Lib/Goals.lean': ''.join(t['thm_stmt']+' '+t['ground_truth_proof']+'\n' for t in self.rows),
                      'Lib.lean': 'import Lib.Goals\n', 'Lib/Notes.txt': 'notes', 'NOTICE': 'license',
                      'reference.lean': 'other examples', 'lean-toolchain': (ROOT/'examples/simple/lean-toolchain').read_text()}
        self.archive_status = 0

    def git_show(self, command):
        ref = command[-1]
        pin = importer['BENCHMARK']
        self.assertEqual(command[:1], ['git'])
        if ref == pin + ':data/verisoftbench.jsonl':
            self.assertEqual(command[2:4], ['benchmark-repo', 'show'])
            return b'\n'.join(json.dumps(r).encode() for r in self.rows)
        if ref == pin + ':repos.json':
            self.assertEqual(command[2:4], ['benchmark-repo', 'show'])
            return b'{"repos":{"Core":{"commit":"revision"}}}'
        self.assertEqual(command, ['git', '-C', 'source-repo', 'show', 'revision:lakefile.toml'])
        return self.lake.encode()

    def archive(self, command, stdout):
        self.assertEqual(command, ['git', '-C', 'source-repo', 'archive', '--format=tar', 'revision'])
        data = io.BytesIO()
        with tarfile.open(fileobj=data, mode='w') as archive:
            for name, content in self.files.items():
                raw = content.encode()
                entry = tarfile.TarInfo(name)
                entry.size = len(raw)
                archive.addfile(entry, io.BytesIO(raw))
        process = MagicMock()
        process.stdout = io.BytesIO(data.getvalue() + bytes(131072))
        def finish():
            self.assertEqual(process.stdout.read(1), b'')
            return self.archive_status
        process.wait.side_effect = finish
        process.__enter__.return_value = process
        return process

    def prepare(self, ids=('1','2')):
        with patch('subprocess.check_output', side_effect=self.git_show), patch('subprocess.Popen', side_effect=self.archive):
            importer['prepare'](Path('benchmark-repo'), Path('source-repo'), list(ids), self.destination)

    def test_two_theorems_in_one_file_keep_one_edit_target_and_all_notices(self):
        self.prepare()
        self.assertEqual(json.loads((self.destination/'proof-files.json').read_text()), ['Lib/Goals.lean'])
        self.assertEqual(json.loads((self.destination/'config.json').read_text())['theorem_names'], ['first', 'second'])
        self.assertEqual((self.destination/'Lib/Goals.lean').read_text(), 'theorem first : True := by sorry\ntheorem second : True := by sorry\n')
        self.assertEqual((self.destination/'Proofs/Challenge.lean').read_text(), 'import Lib.Goals\n')
        self.assertEqual((self.destination/'NOTICE').read_text(), 'license')
        self.assertTrue((self.destination/'Lib.lean').is_file())
        self.assertFalse((self.destination/'Lib/Notes.txt').exists())
        self.assertFalse((self.destination/'reference.lean').exists())
        with self.assertRaisesRegex(ValueError, 'already exists'):
            self.prepare()

    def test_requires_distinct_requested_and_published_ids(self):
        for ids in ([], ['1', '1']):
            with self.subTest(ids=ids), self.assertRaisesRegex(ValueError, 'distinct task IDs'):
                self.prepare(ids)
        self.rows.append(dict(self.rows[0], thm_name='unrelated'))
        with self.assertRaisesRegex(ValueError, 'duplicate benchmark task'):
            self.prepare()
        self.assertFalse(self.destination.exists())

    def test_other_toolchain_is_reported_and_the_original_target_is_preserved(self):
        self.files['lean-toolchain'] = 'leanprover/lean4:v4.24.0\n'
        self.prepare(['1'])
        challenge = (self.destination/'Proofs/Challenge.lean').read_text()
        self.assertIn('leanprover/lean4:v4.24.0', challenge)
        self.assertIn('import Lib.Goals', challenge)
        source = (self.destination/'Lib/Goals.lean').read_text()
        self.assertIn('theorem first : True := by sorry', source)
        self.assertIn('theorem second : True := by trivial', source)

    def test_only_libraries_available_to_the_prepared_runtime_can_be_used(self):
        self.rows[1]['lean_root'] = 'Other'
        with self.assertRaisesRegex(ValueError, 'same repository'):
            self.prepare()
        self.rows[1]['lean_root'] = 'Core'
        for lake, message in (('name = "x"', 'root-layout'), ('srcDir="src"\n'+self.lake, 'root-layout'),
                              (self.lake+'srcDir="lib"\n', 'root-layout'),
                              (self.lake.replace('"Lib"', '"Proofs"'), 'reserved'),
                              (self.lake+'\n[[require]]\nname="missing"\n', 'missing')):
            with self.subTest(message=message), self.assertRaisesRegex(ValueError, message):
                self.lake, old = lake, self.lake
                try:
                    self.prepare()
                finally:
                    self.lake = old
            self.assertFalse(self.destination.exists())

    def test_incomplete_archive_or_missing_proof_produces_no_workspace(self):
        self.archive_status = 1
        with self.assertRaisesRegex(ValueError, 'could not read pinned source'):
            self.prepare()
        self.assertFalse(self.destination.exists())
        self.archive_status = 0
        self.rows[1]['rel_path'] = 'reference.lean'
        with self.assertRaisesRegex(ValueError, 'outside the prepared Lean libraries'):
            self.prepare()
        self.rows[1]['rel_path'] = 'Lib/Goals.lean'
        self.rows[0]['ground_truth_proof'] = 'by trivial'
        with self.assertRaisesRegex(ValueError, 'separate := proof body'):
            self.prepare()
        self.assertFalse(self.destination.exists())

    def test_cli_reports_input_errors_and_can_prepare_from_the_pinned_archive(self):
        argv = [str(SCRIPT), 'benchmark-repo', 'source-repo', str(self.destination), '--tasks']
        with patch('subprocess.check_output', side_effect=self.git_show), patch('subprocess.Popen', side_effect=self.archive):
            with patch.object(sys, 'argv', argv+['unknown']), redirect_stderr(io.StringIO()) as error, self.assertRaises(SystemExit):
                runpy.run_path(str(SCRIPT), run_name='__main__')
            self.assertIn('cannot prepare benchmark project', error.getvalue())
            with patch.object(sys, 'argv', argv+['1','2']):
                runpy.run_path(str(SCRIPT), run_name='__main__')
        self.assertTrue((self.destination/'config.json').is_file())
