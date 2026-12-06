"""Check imported proof inputs against the real independent verifier and prepared Mathlib."""
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest


ROOT = Path(__file__).resolve().parents[2]
SCRIPTS = ROOT / 'scripts'


def commit_files(root, files):
    root.mkdir()
    for name, source in files.items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(source.encode())
    for args in (['init', '-q'], ['add', '.'], ['-c', 'user.name=Fixture', '-c', 'user.email=test@example.org', 'commit', '-qm', 'Benchmark fixture']):
        subprocess.run(['git', *args], cwd=root, check=True)
    return subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=root, text=True).strip()


def prepare_cli(script, reference, output):
    subprocess.run([sys.executable, str(SCRIPTS/script), str(reference), str(output)], check=True)
    record, = json.loads((output/'problems.json').read_text())
    return Path(record['template'])


class ImportedProofs(unittest.TestCase):
    def test_source_checkouts_to_verified_candidates(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            putnam_src = root/'putnam-git'
            commit_files(putnam_src, {
                'lean4/LICENSE':'fixture notice',
                'lean4/src/putnam_fixture.lean':('import Mathlib\r\nabbrev given_answer : Nat := sorry\r\n-- 2\r\n'
                                                'theorem putnam_fixture : given_answer = 2 := by sorry\r\n'),
            })
            putnam = prepare_cli('prepare-putnambench.py', putnam_src, root/'putnam')
            verina_src = root/'verina-git'
            task = {'id':'verina_basic_1', 'lean_file':'task.lean', 'description_file':'task.md', 'signature':{'name':'sample'}}
            prefix = 'datasets/verina/verina_basic_1/'
            commit_files(verina_src, {
                prefix+'task.json': json.dumps(task), prefix+'task.md': 'Prove that the fixture holds.',
                prefix+'task.lean': ('import Mathlib\n-- !benchmark @start proof_aux\n'
                                     'theorem fixture_hint : True := trivial\n-- !benchmark @end proof_aux\n'
                                     'theorem sample_spec_satisfied : True := by\n  -- !benchmark @start proof\n'
                                     '  exact fixture_hint\n  -- !benchmark @end proof\n'),
            })
            verina = prepare_cli('prepare-verina.py', verina_src, root/'verina')
            repo = root/'library-git'
            revision = commit_files(repo, {'lakefile.toml':'name = "demo"\n[[lean_lib]]\nname = "Lib"\n',
                                           'Lib.lean':'import Lib.Goals\n',
                                           'Lib/Goals.lean':'theorem from_library : True := by trivial\n'})
            bench = root/'verisoft-git'
            row = {'id':1, 'lean_root':'Demo', 'rel_path':'Lib/Goals.lean', 'thm_name':'from_library',
                   'thm_stmt':'theorem from_library : True', 'ground_truth_proof':':= by trivial'}
            revision = commit_files(bench, {'repos.json':json.dumps({'repos':{'Demo':{'commit':revision}}}),
                                            'data/verisoftbench.jsonl':json.dumps(row)+'\n'})
            verisoft = root/'verisoft'
            prepare = runpy.run_path(str(SCRIPTS/'prepare-verisoftbench.py'))['prepare']
            # The benchmark revision and its registry both refer to local Git objects.
            prepare.__globals__['BENCHMARK'] = revision
            prepare(bench, repo, ['1'], verisoft)

            for template, relpath, term in ((putnam,'Proofs/Solution.lean','rfl'),
                                            (verina,'Proofs/Solution.lean','trivial'),
                                            (verisoft,'Lib/Goals.lean','trivial')):
                with self.subTest(template=template.name):
                    original = (template / relpath).read_text()
                    self.assertEqual(original.count('sorry'), 1)
                    for verdict, source in (('rejected', original), ('verified', original.replace('sorry', term))):
                        candidate = root / f'{template.name}-{verdict}.lean'
                        candidate.write_text(source)
                        store = root / f'{template.name}-{verdict}-store'
                        store.mkdir()
                        result = subprocess.run([
                            str(ROOT/'harness/target/debug/harness'), '--template', str(template), '--store', str(store),
                            '--packages', os.environ['HARNESS_PACKAGES'], '--verify-only', str(candidate)],
                            cwd=ROOT, capture_output=True, text=True, timeout=300)
                        receipts = list(store.rglob('reverification/result.json'))
                        self.assertEqual(len(receipts), 1, result.stderr)
                        receipt = json.loads(receipts[0].read_text())
                        self.assertEqual(receipt['status'], verdict, receipt)
                        self.assertEqual(result.returncode, 0 if verdict == 'verified' else 1, result.stderr)
                        self.assertEqual(Path(receipt['candidate']).read_text(), source)


if __name__ == '__main__':
    unittest.main()
