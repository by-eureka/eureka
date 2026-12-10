"""Submit a First Proof answer only when referees confirm it, and abstain otherwise."""
from contextlib import redirect_stderr, redirect_stdout
import importlib.util
from io import StringIO
import json
import os
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
import time
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / 'scripts/first-proof.py'
FIXTURES = Path(__file__).resolve().parent / 'fixtures'
spec = importlib.util.spec_from_file_location('first_proof', SCRIPT)
fp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fp)

PROOF = '% claim: proved\nWrite $n = 2k$, so $n^2 = 4k^2$.\n'


def problem(fixture, statement='Prove that every even square is divisible by $4$.'):
    return f'% fixture: {json.dumps(fixture)}\n{statement}\n'


def lead(writeup, status='reported'):
    return {'status': status, 'writeup': writeup}


class Rules(unittest.TestCase):
    def test_claims_and_verdicts_follow_the_harness_rules(self):
        self.assertEqual(fp.claim(PROOF), 'proved')
        self.assertEqual(fp.claim('% claim:partial \nThe odd case is open.'), 'partial')
        self.assertEqual(fp.claim('% claim: none'), 'none')
        for text in ['% claim: proved', '% claim: partial\n \n', 'Proof.\n% claim: proved', '']:
            self.assertIsNone(fp.claim(text), text)
        self.assertEqual(fp.first_line(' VERDICT: accept \nok', fp.VERDICT), 'accept')
        self.assertIsNone(fp.first_line('looks fine\nVERDICT: accept', fp.VERDICT))

    def test_answers_restate_the_problem_and_label_partial_or_missing_solutions(self):
        document = '\\documentclass{amsart}\n\\newcommand{\\R}{\\mathbb{R}}\n\\begin{document}\nShow $f$ on $\\R$.\n\\end{document}\n'
        answer = fp.assemble(document, PROOF, 'proved')
        self.assertTrue(answer.startswith('\\documentclass{amsart}\n\\newcommand{\\R}{\\mathbb{R}}\n\\usepackage'))
        self.assertIn('\\section*{Problem}\nShow $f$ on $\\R$.\n\n\\section*{Solution}\nWrite $n = 2k$', answer)
        self.assertNotIn('% claim', answer)
        self.assertEqual(answer.count('\\begin{document}'), 1)
        self.assertTrue(answer.endswith('\\end{document}\n'))
        partial = fp.assemble('Bound $x$.', '% claim: partial\nThe case $x>0$.', 'partial')
        self.assertTrue(partial.startswith('\\documentclass{article}\n\\usepackage'))
        self.assertIn('\\textbf{This is a partial solution.}', partial)
        self.assertIn('The case $x>0$.\n\\end{document}', partial)
        blank = fp.assemble('\\begin{document}\nBound $x$.')
        self.assertIn('\\section*{Problem}\nBound $x$.\n\n\\section*{Answer}\nNo solution is submitted', blank)
        self.assertEqual(fp.split_document('\\begin{document}\nA\n\\end{document}'), ('', 'A'))


class Latex(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.dir = Path(temp.name)

    def check(self, source, latex=str(FIXTURES / 'first_proof_latex.py')):
        with patch.object(fp, 'LATEX', latex):
            work = self.dir / str(len(list(self.dir.iterdir())))
            return fp.check_latex(source, work)

    def test_compiled_answers_must_fit_the_page_limit(self):
        self.assertEqual(self.check('% pages: 20'), (True, '20 pages'))
        self.assertEqual(self.check('one page'), (True, '1 pages'))
        self.assertEqual(self.check('% pages: 21'), (False, '21 pages'))
        fits, note = self.check('\\undefinedcontrol')
        self.assertFalse(fits)
        self.assertTrue(note.startswith('does not compile: ! Undefined control sequence.'), note)
        self.assertEqual(self.check('% nopdf'), (False, 'pdflatex wrote no PDF'))
        self.assertEqual(self.check('x', latex='no-such-pdflatex-for-tests'),
                         (True, 'not compiled: pdflatex not found'))


class HarnessProcess(unittest.TestCase):
    def test_an_overrunning_harness_is_stopped_then_killed_if_it_ignores_the_stop(self):
        with TemporaryDirectory() as temp:
            temp = Path(temp)
            template = temp / 'template'
            template.mkdir()
            cases = [({'sleep': ['research']}, 1, 124), ({'sleep': ['research'], 'stubborn': True}, 1, 124),
                     ({'research': [], 'exit': 2}, 30, 2)]
            for number, (fixture, seconds, expected) in enumerate(cases):
                (template / 'Problem.tex').write_text(problem(fixture))
                store = temp / f'store-{number}'
                store.mkdir()
                command = [sys.executable, str(FIXTURES / 'first_proof_harness.py'), '--template', str(template),
                           '--store', str(store), '--workflow', 'research']
                started = time.monotonic()
                with patch.object(fp, 'GRACE', 1):
                    code = fp.run_harness(command, temp / f'{number}.log', seconds, dict(os.environ))
                self.assertEqual(code, expected, fixture)
                self.assertLess(time.monotonic() - started, 20)


class Pipeline(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.dir = Path(temp.name)
        self.problems = self.dir / 'problems'
        self.problems.mkdir()
        self.out = self.dir / 'out'
        self.harness = self.dir / 'harness'
        self.harness.write_text(f'#!/bin/sh\nexec "{sys.executable}" "{FIXTURES / "first_proof_harness.py"}" "$@"\n')
        self.harness.chmod(0o755)

    def main(self, *extra, env=None):
        argv = [str(SCRIPT), str(self.problems), str(self.out), '--harness', str(self.harness),
                '--packages', str(self.dir), '--image', 'fixture', '--budget-hours', '1', *extra]
        settings = {'PATH': os.environ['PATH'], 'MODEL': 'fixture-model', 'BASE_URL': 'http://127.0.0.1:9',
                    'LOGPROBS': 'false'} if env is None else env
        with patch.dict(os.environ, settings, clear=True), patch.object(sys, 'argv', argv), \
             patch.object(fp, 'LATEX', str(FIXTURES / 'first_proof_latex.py')), patch.object(fp, 'MARGIN', 0), \
             redirect_stdout(StringIO()) as output, redirect_stderr(StringIO()) as errors:
            fp.main()
        self.errors = errors.getvalue()
        return output.getvalue()

    def answer(self, name):
        return (self.out / 'answers' / f'{name}.tex').read_text(), \
            json.loads((self.out / 'answers' / f'{name}.json').read_text())

    def test_only_confirmed_write_ups_are_submitted_and_everything_else_abstains(self):
        rejected = '% claim: proved\n% referees: accept reject\nA flawed proof.\n'
        partial = '% claim: partial\n% referees: accept partial\nThe even case.\n'
        accepted = '% claim: proved\n% referees: accept accept\n' + PROOF.split('\n', 1)[1]
        fixtures = {
            'a-proof': [lead(rejected), lead(accepted), lead(partial)],
            'b-partial': [lead(partial), None, lead(rejected, status='not_submitted')],
            'c-none': [lead('% claim: none\n'), lead('Proof without a claim line.'), None,
                       lead('% claim: proved\n% referees: accept failed\nA proof.\n'),
                       lead('% claim: proved\n% referees: accept missing\nA proof.\n'),
                       lead('% claim: proved\n% referees: accept partial\nA proof.\n')],
            'd-latex': [lead('% claim: proved\n% referees: accept accept\n\\undefinedcontrol\n'),
                        lead('% claim: proved\n% referees: accept accept\n% pages: 25\nLong.\n')],
        }
        for name, research in fixtures.items():
            (self.problems / f'{name}.tex').write_text(problem({'research': research}))
        (self.problems / 'notes.txt').write_text('not a problem')
        key = self.dir / 'key'
        key.write_text('fixture-key\n')
        env = {'PATH': os.environ['PATH'], 'API_KEY_FILE': str(key), 'BASE_URL': 'http://127.0.0.1:9'}
        printed = self.main('--leads', '3', '--parallel', '3', '--', '--effort', 'low', env=env)
        self.assertEqual(sorted(printed.splitlines()),
                         ['a-proof: proved', 'b-partial: partial', 'c-none: no solution', 'd-latex: no solution'])

        text, record = self.answer('a-proof')
        statement = (self.problems / 'a-proof.tex').read_text().strip()
        self.assertIn(f'\\section*{{Problem}}\n{statement}\n\n\\section*{{Solution}}', text)
        self.assertIn('\\section*{Solution}\n% referees: accept accept\nWrite $n = 2k$', text)
        self.assertEqual(record['chosen'], 'attempt-000002')
        self.assertEqual([c['verdicts'] for c in record['candidates'] if 'verdicts' in c],
                         [['accept', 'reject'], ['accept', 'accept']])
        self.assertNotIn('verdicts', record['candidates'][2], 'a partial answer is refereed only when needed')
        argv = json.loads((self.out / 'problems/a-proof/run-1/research/argv.json').read_text())
        for expected in [['--workflow', 'research'], ['--agents', '3'], ['--base-url', 'http://127.0.0.1:9'],
                         ['--model', 'deepseek-flash'], ['--effort', 'low'], ['--logprobs=true']]:
            self.assertIn(expected, [argv[i:i + len(expected)] for i in range(len(argv))])
        referee = json.loads((self.out / 'problems/a-proof/run-1/referee-attempt-000001/argv.json').read_text())
        self.assertEqual(referee[referee.index('--workflow') + 1], 'referee')
        self.assertEqual(referee[referee.index('--agents') + 1], '2')
        self.assertEqual((self.out / 'problems/a-proof/run-1/referee-attempt-000002/template/Writeup.tex').read_text(),
                         accepted)

        text, record = self.answer('b-partial')
        self.assertIn('\\textbf{This is a partial solution.}', text)
        self.assertEqual([c['status'] for c in record['candidates']], ['not_submitted', 'reported'])
        self.assertEqual(record['chosen'], 'attempt-000001')

        text, record = self.answer('c-none')
        self.assertIn('No solution is submitted for this problem.', text)
        self.assertNotIn('A proof.', text.split('\\section*{Answer}')[1])
        self.assertEqual([c['verdicts'] for c in record['candidates']],
                         [['accept', 'reject'], ['accept', 'reject'], ['accept', 'partial']])
        self.assertIsNone(record['answer'])

        text, record = self.answer('d-latex')
        self.assertIn('No solution is submitted', text)
        self.assertEqual([c['latex'] for c in record['candidates']][1], '25 pages')
        self.assertTrue(record['candidates'][0]['latex'].startswith('does not compile'))
        self.assertFalse(any('verdicts' in c for c in record['candidates']))

        summary = json.loads((self.out / 'summary.json').read_text())
        self.assertEqual([row['problem'] for row in summary], sorted(fixtures))

        # A rerun keeps existing answers and works again on a problem whose answer was removed.
        (self.out / 'answers/c-none.tex').unlink()
        self.assertEqual(self.main('--', '--effort', 'low', env=env).splitlines(), ['c-none: no solution'])
        self.assertTrue((self.out / 'problems/c-none/run-2/research/argv.json').is_file())
        self.assertFalse((self.out / 'problems/a-proof/run-2').exists())

        # Flags after `--` replace the driver's defaults, and a failed research run is reported.
        (self.out / 'answers/c-none.tex').unlink()
        (self.problems / 'c-none.tex').write_text(problem({'research': [], 'exit': 1}))
        self.main('--', '--max-turns', '8', '--model', 'other', env=env)
        self.assertIn('c-none: research run failed, see ', self.errors)
        argv = json.loads((self.out / 'problems/c-none/run-3/research/argv.json').read_text())
        self.assertEqual((argv.count('--max-turns'), argv.count('--model')), (1, 1))
        self.assertEqual(argv[-4:], ['--max-turns', '8', '--model', 'other'])

    def test_inputs_and_credentials_are_checked_before_any_run(self):
        with self.assertRaises(SystemExit):
            self.main()
        (self.problems / 'p.tex').write_text(problem({'research': []}))
        for extra, env in [(['--referees', '0'], None), ([], {'PATH': os.environ['PATH']})]:
            with self.subTest(extra=extra), self.assertRaises(SystemExit):
                self.main(*extra, env=env)
        self.assertFalse(self.out.exists())
        self.main('--', '--no-bearer-auth', env={'PATH': os.environ['PATH']})
        self.assertIn('No solution is submitted', self.answer('p')[0])
        # A harness that cannot start leaves a blank answer and the reason, not a stopped batch.
        (self.problems / 'q.tex').write_text(problem({'research': []}))
        self.harness = self.dir / 'missing-harness'
        self.main('--', '--no-bearer-auth', env={'PATH': os.environ['PATH']})
        text, record = self.answer('q')
        self.assertIn('No solution is submitted', text)
        self.assertTrue(record['error'].startswith('FileNotFoundError'), record)
        self.assertIsNone(record['answer'])
        argv = [str(SCRIPT), '--help']
        with patch.object(sys, 'argv', argv), redirect_stdout(StringIO()) as output, self.assertRaises(SystemExit):
            runpy.run_path(str(SCRIPT), run_name='__main__')
        self.assertIn('Answer First Proof problems', output.getvalue())


if __name__ == '__main__':
    unittest.main()
