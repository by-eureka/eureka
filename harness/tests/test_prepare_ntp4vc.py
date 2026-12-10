"""Prepare a complete local NTP4VC inventory and check the delivered proof inputs."""
import hashlib
import json
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest


ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / 'scripts/prepare-ntp4vc.py'
prepare = runpy.run_path(str(SCRIPT))


class BenchmarkPreparation(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temp = TemporaryDirectory()
        cls.addClassCleanup(temp.cleanup)
        cls.reference = Path(temp.name)
        cls.paths = [f'data/why3/pearl/T{i:03}.lean' for i in range(1, 601)]
        cls.manifest = cls.reference / 'test_set.lean.txt.lst'
        cls.manifest.write_text('\n'.join(cls.paths) + '\n')
        def write(path, text):
            path = cls.reference / path
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(text.encode())
        write('generation/lean/Why3/Base.lean', 'import Mathlib\n-- List.Sorted\n')
        write('data/why3/pearl/Common.lean', 'import Why3.Base\n')
        for i, path in enumerate(cls.paths, 1):
            source = f'import pearl.Common\nimport Why3.Base\nnamespace Tasks\ntheorem goal{i} : True := by sorry\nend Tasks\n'
            write(path, source.replace('\n', '\r\n') if i == 1 else source)
        for args in (['init', '-q'], ['add', '.'], ['-c', 'user.name=Fixture', '-c', 'user.email=t@example.org', 'commit', '-qm', 'Tasks']):
            subprocess.run(['git', *args], cwd=cls.reference, check=True)

    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.output = Path(temp.name)
        self.policies = self.output / 'policies.jsonl'
        self.rows = [dict(module=f'NTPInputs.NTP{i:03}', permitted_axioms=['propext', 'Why3.supplied']) for i in range(1, 601)]

    def write_policies(self, rows):
        self.policies.write_text(''.join(json.dumps(row) + '\n' for row in rows))

    def test_image_and_600_templates_retain_exact_sources_and_policies(self):
        def cli(*args):
            subprocess.run([sys.executable, str(SCRIPT), str(self.reference), str(self.output), *args],
                           capture_output=True, text=True, check=True)
        cli('--support-only')
        image = self.output / 'image'
        self.assertEqual(json.loads((image / 'modules.json').read_text()), ['pearl.Common', 'Why3.Base'])
        self.assertIn('List.Pairwise', (image / 'ntpSupport/Why3/Base.lean').read_text())
        self.assertEqual({p.name for p in (image / 'ntpSupport/pearl').iterdir()}, {'Common.lean'})
        summary = json.loads((self.output / 'preparation.json').read_text())
        self.assertEqual((summary['tasks'], summary['support_modules']), (600, 2))
        shutil.copytree(image / 'project', self.output / 'prepared-project')
        self.write_policies(self.rows)
        cli('--policies', str(self.policies))
        records = json.loads((self.output / 'problems.json').read_text())
        self.assertEqual(len(records), 600)
        revision = subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=self.reference, text=True).strip()
        for i, (record, path) in enumerate(zip(records, self.paths), 1):
            original = (self.reference / path).read_bytes()
            self.assertEqual(record['key'], f'NTP{i:03}')
            self.assertEqual(record['source_revision'], revision)
            self.assertEqual(record['input_sha256'], hashlib.sha256(original).hexdigest())
            self.assertEqual(record['supplied_axioms'], ['Why3.supplied'])
            template = Path(record['template'])
            for module in ('Challenge', 'Solution'):
                self.assertEqual((template / 'Proofs' / (module + '.lean')).read_bytes(), original)
            config = json.loads((template / 'config.json').read_text())
            self.assertEqual(config['theorem_names'], [f'Tasks.goal{i}'])
            self.assertEqual(config['permitted_axioms'], self.rows[i-1]['permitted_axioms'])
            self.assertIn('Proofs/Solution.lean', Path(record['prompt_file']).read_text())
        with self.assertRaisesRegex(ValueError, 'Templates already exist'):
            prepare['templates'](self.reference, self.output, self.policies)

    def test_invalid_compiled_policies_leave_the_batch_retryable(self):
        # Preflight the last task before writing the first task.
        shutil.copytree(ROOT / 'examples/simple', self.output / 'prepared-project',
                        ignore=shutil.ignore_patterns('.lake', '.beam'))
        for rows, message in ((self.rows[:-1], 'every original input'),
                              (self.rows + [self.rows[0]], 'uplicate'),
                              (self.rows[:-1] + [dict(self.rows[-1], permitted_axioms='propext')], 'list of axiom names'),
                              (self.rows[:-1] + [dict(self.rows[-1], permitted_axioms=['sorryAx'])], 'admission'),
                              (self.rows[:-1] + [dict(self.rows[-1], permitted_axioms=['foo._native.bar'])], 'native')):
            with self.subTest(message=message):
                self.write_policies(rows)
                with self.assertRaisesRegex(ValueError, message):
                    prepare['templates'](self.reference, self.output, self.policies)
                self.assertFalse((self.output / 'templates').exists())
                self.assertFalse((self.output / 'problems.json').exists())
