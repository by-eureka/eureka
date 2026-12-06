"""Check how a compiled benchmark policy becomes the verifier configuration."""
from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import json
from pathlib import Path
import runpy
import shutil
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock, patch


ROOT = Path(__file__).resolve().parents[2]
prepare = runpy.run_path(str(ROOT / 'scripts/prepare-ntp4vc.py'))
templates = prepare['templates']


class CompiledPolicies(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.output = self.root / 'batch'
        self.output.mkdir()
        self.policies = self.root / 'policies.jsonl'
        self.records = [dict(key=f'NTP{i:03}', source_path=f'T{i}.lean', theorem_name=f'Task.t{i}') for i in (1, 2)]

    def prepare(self, policies):
        self.policies.write_text(''.join(json.dumps(row) + '\n' for row in policies))
        with patch.dict(templates.__globals__, {'inventory': lambda _: (self.records, {})}):
            templates(self.root, self.output, self.policies)

    def test_compiled_names_map_to_the_correct_target_regardless_of_order(self):
        shutil.copytree(ROOT / 'examples/core', self.output / 'prepared-project')
        for record in self.records:
            (self.root / record['source_path']).write_text(record['theorem_name'])
        rows = [dict(module='NTPInputs.' + r['key'], permitted_axioms=['Quot.sound', r['theorem_name'] + '_axiom'])
                for r in reversed(self.records)]
        self.prepare(rows)
        for record in json.loads((self.output / 'problems.json').read_text()):
            self.assertEqual(record['supplied_axioms'], [record['theorem_name'] + '_axiom'])
            config = json.loads((Path(record['template']) / 'config.json').read_text())
            self.assertEqual(config['permitted_axioms'], ['Quot.sound', *record['supplied_axioms']])
        with self.assertRaisesRegex(ValueError, 'already exist'):
            self.prepare(rows)

    def test_every_target_needs_one_list_of_usable_axioms(self):
        first = dict(module='NTPInputs.NTP001', permitted_axioms=[])
        second = dict(module='NTPInputs.NTP002', permitted_axioms=[])
        for rows, message in (([first], 'every original input'), ([first, first], 'duplicate'),
                              ([first, dict(second, permitted_axioms=[None])], 'list of axiom names'),
                              ([first, dict(second, permitted_axioms=['sorryAx'])], 'admission'),
                              ([first, dict(second, permitted_axioms=['Task._native.x'])], 'native')):
            with self.subTest(message=message), self.assertRaisesRegex(ValueError, message):
                self.prepare(rows)
        self.assertFalse((self.output / 'templates').exists())


class InventoryTests(unittest.TestCase):
    def setUp(self):
        self.reference = Path('/benchmark-fixture')
        self.tasks = [f'data/why3/pearl/T{i:03}.lean' for i in range(1, 601)]
        self.module_reads = []
        self.contents = {
            'test_set.lean.txt.lst': '\n'.join(self.tasks),
            'generation/lean/Why3/Base.lean': 'import Mathlib.Data.Nat.Basic\n',
            'data/why3/frama_c/Shared.lean': 'import Why3.Base\n',
        }

    def inventory(self, task):
        def read_text(path):
            key = path.relative_to(self.reference).as_posix()
            self.module_reads.append(key)
            return self.contents[key]
        with patch('subprocess.check_output', return_value='revision\n') as git, \
             patch.object(Path, 'read_text', read_text), patch.object(Path, 'read_bytes', return_value=task):
            result = prepare['inventory'](self.reference)
        git.assert_called_once_with(['git', 'rev-parse', 'HEAD'], cwd=self.reference, text=True)
        return result

    def test_transitive_shared_support_is_loaded_once_for_the_entire_inventory(self):
        task = b'import frama_c.Shared\nimport Why3.Base\nnamespace Tasks\ntheorem goal : True := by sorry\n'
        records, support = self.inventory(task)
        self.assertEqual([r['source_path'] for r in records], self.tasks)
        self.assertEqual(records[-1]['key'], 'NTP600')
        self.assertEqual(records[-1]['theorem_name'], 'Tasks.goal')
        self.assertTrue(all(r['source_revision'] == 'revision' for r in records))
        self.assertEqual(list(support), ['frama_c.Shared', 'Why3.Base'])
        self.assertCountEqual(self.module_reads, self.contents.keys())

    def test_rejects_unusable_tasks_and_dependencies_before_collecting_records(self):
        source = b'namespace Tasks\ntheorem goal : True := by sorry\n'
        self.contents['data/why3/pearl/Unfinished.lean'] = 'theorem pending : True := by sorry\n'
        for text, error in ((b'', 'one namespaced target'), (b'import Unlisted.Module\n'+source, 'Unknown benchmark import'),
                            (b'import pearl.T001\n'+source, 'target cannot be'), (b'import pearl.Unfinished\n'+source, 'Admission')):
            with self.subTest(error=error), self.assertRaisesRegex(ValueError, error):
                self.inventory(text)
        for paths in ([self.tasks[0]], [self.tasks[0]] * 600):
            self.contents['test_set.lean.txt.lst'] = '\n'.join(paths)
            with self.assertRaisesRegex(ValueError, '600 distinct'):
                self.inventory(source)

    def test_support_image_keeps_reference_inputs_out_of_the_lean_package(self):
        dependencies = {'Why3.Base': ('upstream/Base.lean', 'def compat := List.Sorted\n'),
                        'pearl.Shared': ('upstream/Shared.lean', 'import Why3.Base\n')}
        build = prepare['support_image']
        with TemporaryDirectory() as tmp, patch.dict(build.__globals__, {'inventory': lambda _: ([{'source_revision':'rev'}], dependencies)}):
            root = Path(tmp)
            build(self.reference, root)
            package = root / 'image/ntpSupport'
            self.assertEqual((package / 'Why3/Base.lean').read_text(), 'def compat := List.Pairwise\n')
            self.assertEqual((package / 'pearl/Shared.lean').read_text(), 'import Why3.Base\n')
            self.assertCountEqual([p.name for p in package.glob('*.lean')], ['Why3.lean', 'pearl.lean', 'frama_c.lean'])
            self.assertIn('name = "ntpSupport"', (package / 'lakefile.toml').read_text())
            self.assertEqual(json.loads((root / 'preparation.json').read_text())['support_modules'], 2)


class PreparationCommand(unittest.TestCase):
    def test_each_mode_receives_the_resolved_reference_and_output(self):
        main = prepare['main']
        for options in (['--support-only'], ['--policies', 'policies.jsonl']):
            image, batch = Mock(), Mock()
            argv = ['prepare-ntp4vc.py', 'source-checkout', 'batch', *options]
            with self.subTest(options=options), patch.object(sys, 'argv', argv), redirect_stdout(StringIO()) as message, \
                 patch.dict(main.__globals__, {'support_image':image, 'templates':batch}):
                main()
            paths = (Path('source-checkout').resolve(), Path('batch').resolve())
            if options == ['--support-only']:
                image.assert_called_once_with(*paths)
                batch.assert_not_called()
                self.assertIn('support image context', message.getvalue())
            else:
                batch.assert_called_once_with(*paths, Path('policies.jsonl'))
                image.assert_not_called()
                self.assertIn('600 templates', message.getvalue())

    def test_entrypoint_requires_one_preparation_mode(self):
        script = ROOT / 'scripts/prepare-ntp4vc.py'
        with patch.object(sys, 'argv', [str(script), 'source', 'out']), redirect_stderr(StringIO()) as message:
            with self.assertRaises(SystemExit) as error:
                runpy.run_path(str(script), run_name='__main__')
        self.assertEqual(error.exception.code, 2)
        self.assertIn('--support-only', message.getvalue())
        self.assertIn('--policies', message.getvalue())
