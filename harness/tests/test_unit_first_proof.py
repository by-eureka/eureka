"""Submit a First Proof answer only when referees confirm it, revise when they do not, and abstain otherwise."""
from contextlib import redirect_stderr, redirect_stdout
import importlib.util
from io import StringIO
import json
import os
from pathlib import Path
import runpy
import signal
import subprocess
import sys
from tempfile import TemporaryDirectory
import threading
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


def verdicts(*names):
    return f'% claim: proved\n% referees: {" ".join(names)}\nA proof.\n'


class Rules(unittest.TestCase):
    def test_claims_and_verdicts_follow_the_harness_rules(self):
        self.assertEqual(fp.claim(PROOF), 'proved')
        self.assertEqual(fp.claim('% claim:partial \nThe odd case is open.'), 'partial')
        self.assertEqual(fp.claim('% claim: none'), 'none')
        for text in ['% claim: proved', '% claim: partial\n \n', 'Proof.\n% claim: proved', '']:
            self.assertIsNone(fp.claim(text), text)
        self.assertEqual(fp.first_line(' VERDICT: accept \nok', fp.VERDICT), 'accept')
        self.assertIsNone(fp.first_line('looks fine\nVERDICT: accept', fp.VERDICT))

    def test_answers_restate_the_problem_and_give_the_proof_or_no_solution(self):
        document = '\\documentclass{amsart}\n\\newcommand{\\R}{\\mathbb{R}}\n\\begin{document}\nShow $f$ on $\\R$.\n\\end{document}\n'
        answer = fp.assemble(document, PROOF, 'proved')
        self.assertTrue(answer.startswith('\\documentclass{amsart}\n\\newcommand{\\R}{\\mathbb{R}}\n\\usepackage'))
        self.assertIn('\\section*{Problem}\nShow $f$ on $\\R$.\n\n' + fp.THEOREMS + '\\section*{Solution}\nWrite $n = 2k$',
                      answer)
        self.assertNotIn('% claim', answer)
        self.assertEqual(answer.count('\\begin{document}'), 1)
        self.assertTrue(answer.endswith('\\end{document}\n'))
        plain = fp.assemble('Bound $x$.', '% claim: proved\nThe bound.', 'proved')
        self.assertTrue(plain.startswith('\\documentclass{article}\n\\usepackage'))
        self.assertIn('\\section*{Solution}\nThe bound.\n\\end{document}', plain)
        blank = fp.assemble('\\begin{document}\nBound $x$.')
        self.assertIn('\\section*{Problem}\nBound $x$.\n\n\\section*{Answer}\nNo solution is submitted', blank)
        self.assertEqual(fp.split_document('\\begin{document}\nA\n\\end{document}'), ('', 'A'))

    def test_a_write_up_with_its_own_preamble_lines_still_makes_one_document(self):
        whole = ('% claim: proved\n\\documentclass{article}\n\\usepackage{tikz-cd}\n\\newcommand{\\N}{\\mathbb{N}}\n\n'
                 '\\begin{document}\n\\usepackage{mathrsfs}\nProof on $\\N$.\n\\end{document}\n')
        answer = fp.assemble('Show it.', whole, 'proved')
        self.assertTrue(answer.startswith('\\documentclass{article}\n\\usepackage{tikz-cd}\n\\newcommand{\\N}{\\mathbb{N}}\n'
                                          '\\usepackage{mathrsfs}\n' + fp.SUPPORT + '\\begin{document}\n'), answer)
        self.assertTrue(answer.endswith('\\section*{Solution}\nProof on $\\N$.\n\\end{document}\n'), answer)
        loose = fp.assemble('Show it.', '% claim: proved\n\\usepackage{mathrsfs}\n\\documentclass{article}\nThe case $\\mathscr{C}$.',
                            'proved')
        self.assertIn('\\usepackage{mathrsfs}\n' + fp.SUPPORT, loose)
        self.assertIn('\\section*{Solution}\nThe case $\\mathscr{C}$.\n\\end{document}', loose)
        for text in (answer, loose):
            self.assertEqual((text.count('\\documentclass'), text.count('\\begin{document}')), (1, 1), text)
        self.assertNotIn('\\newtheorem', fp.assemble('Show it.'))

    def test_revisions_start_from_the_most_promising_write_up_and_say_why_it_failed(self):
        latex = {'claim': 'proved', 'latex': 'does not compile: ! Undefined control sequence.'}
        one = {'claim': 'proved', 'verdicts': ['accept', 'reject'], 'reports': ['VERDICT: accept\nFine.', '']}
        two = {'claim': 'proved', 'verdicts': ['reject', 'reject'], 'reports': []}
        partial = {'claim': 'partial'}
        self.assertIs(fp.most_promising([partial, latex, two, one]), one)
        self.assertIs(fp.most_promising([partial, latex]), latex)
        self.assertIs(fp.most_promising([partial]), partial)
        self.assertEqual(fp.reviews(partial), fp.REVIEW_HEADER + fp.PARTIAL_REVIEW)
        self.assertIsNone(fp.most_promising([]))
        review = fp.reviews(one)
        self.assertTrue(review.startswith(fp.REVIEW_HEADER))
        self.assertIn('## Referee 1\n\nVERDICT: accept\nFine.\n\n## Referee 2\n\n(no report)\n', review)
        self.assertIn('## LaTeX check\n\nThe answer was not refereed: it does not compile: ! Undefined',
                      fp.reviews(latex))

    def test_problems_come_from_first_proof_input_or_a_directory(self):
        with TemporaryDirectory() as temp:
            temp = Path(temp)
            (temp / 'input.json').write_text(json.dumps({'problems': [{'id': 'P1', 'latex': 'A.'},
                                                                      {'id': 'p_2.b', 'latex': 'B.'}]}))
            self.assertEqual(fp.load_problems(temp / 'input.json'), [('P1', 'A.'), ('p_2.b', 'B.')])
            (temp / 'b.tex').write_text('B.')
            (temp / 'a.tex').write_text('A.')
            self.assertEqual(fp.load_problems(temp), [('a', 'A.'), ('b', 'B.')])
            (temp / 'bad.json').write_text(json.dumps({'problems': [{'id': '../x', 'latex': ''}]}))
            with self.assertRaisesRegex(ValueError, "problem id '../x' is not a safe file name"):
                fp.load_problems(temp / 'bad.json')

    def test_each_run_gets_one_key_named_for_its_provider(self):
        both = {'DEEPSEEK_API_KEY': 'deepseek', 'OPENAI_API_KEY': 'openai', 'PATH': '/bin'}
        keys = lambda env: {name: value for name, value in fp.model_env(env).items() if name.endswith('_API_KEY')}
        for base, env, expected in [
            ('https://api.openai.com/v1', both, {'OPENAI_API_KEY': 'openai'}),
            ('https://api.openai.com/v1', {'DEEPSEEK_API_KEY': 'deepseek'}, {}),
            ('https://api.deepseek.com', both, {'DEEPSEEK_API_KEY': 'deepseek'}),
            (None, {'OPENAI_API_KEY': 'gateway'}, {'DEEPSEEK_API_KEY': 'gateway'}),
            ('http://127.0.0.1:30000/v1', {}, {}),
        ]:
            with self.subTest(base=base, env=env):
                self.assertEqual(keys({**env, **({'BASE_URL': base} if base else {})}), expected)
        with TemporaryDirectory() as temp:
            key = Path(temp) / 'key'
            key.write_text('rotated\n')
            self.assertEqual(keys({**both, 'API_KEY_FILE': str(key), 'BASE_URL': 'https://api.openai.com/v1'}),
                             {'OPENAI_API_KEY': 'rotated'})
        self.assertEqual(fp.model_env(both)['PATH'], '/bin')

    def test_reasoning_and_provider_usage_are_read_from_saved_responses(self):
        with TemporaryDirectory() as temp:
            response = Path(temp) / 'response.json'
            items = [{'type': 'reasoning', 'content': [{'text': 'abc'}, {'type': 'reasoning_text'}]},
                     {'type': 'reasoning', 'content': None}, {'type': 'message', 'content': [{'text': 'xyz'}]}]
            for saved, usage in [({'response': {'provider_usage': {'prompt_tokens': 9}, 'usage': {}}},
                                  {'prompt_tokens': 9}),
                                 ({'response': {'usage': {'input_tokens': 9}}}, {'input_tokens': 9}),
                                 ({'response': None}, None), ({}, None)]:
                response.write_text(json.dumps({'items': items, **saved}))
                self.assertEqual(fp.response_details(response), {'reasoning_chars': 3, 'provider_usage': usage})
            missing = {'reasoning_chars': None, 'provider_usage': None}
            for text in ['[]', '{}', 'not json']:
                response.write_text(text)
                self.assertEqual(fp.response_details(response), missing, text)
            self.assertEqual(fp.response_details(Path(temp) / 'missing.json'), missing)
            self.assertEqual(fp.response_details(''), missing)


class Container(unittest.TestCase):
    def test_the_image_builds_the_beam_commit_this_checkout_pins(self):
        dockerfile = (ROOT / 'harness/deploy/first-proof.Dockerfile').read_text()
        pinned = dockerfile.split('ARG BEAM_REV=', 1)[1].split()[0]
        gitlink = subprocess.run(['git', '-C', str(ROOT), 'ls-tree', 'HEAD', 'lean-beam'],
                                 capture_output=True, text=True, check=True).stdout.split()
        self.assertEqual(gitlink[:3], ['160000', 'commit', pinned])


class Latex(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.dir = Path(temp.name)

    def check(self, source, latex=str(FIXTURES / 'first_proof_latex.py')):
        with patch.object(fp, 'LATEX', latex):
            work = self.dir / str(len(list(self.dir.iterdir())))
            return fp.check_latex(source, work)

    def test_packages_missing_here_are_left_out_of_the_check_only(self):
        statement = ('\\documentclass{article}\n\\usepackage[x]{amsmath, absentone,\n absenttwo}\n'
                     '\\usepackage{absentthree}\n\\begin{document}\nShow $x$.\n\\end{document}\n')
        with patch.object(fp, 'LATEX', str(FIXTURES / 'first_proof_latex.py')):
            self.assertEqual(fp.checkable(statement, self.dir / 'a'), (
                '\\documentclass{article}\n\\usepackage[x]{amsmath}\n\n\\begin{document}\nShow $x$.\n\\end{document}\n',
                '1 pages, without absentone, absenttwo, absentthree'))
            # A package that another package loads cannot be left out.
            self.assertEqual(fp.checkable('% loads absentdeep\n\\begin{document}\nx', self.dir / 'b'),
                             (None, "does not compile: ! LaTeX Error: File `absentdeep.sty' not found."))
            self.assertEqual(fp.checkable('\\brokenpreamble\n\\begin{document}\nx', self.dir / 'c'),
                             (None, 'does not compile: ! Undefined control sequence. l.3 \\brokenpreamble'))

    def test_compiled_answers_must_fit_the_page_limit(self):
        self.assertEqual(self.check('% pages: 20'), (True, '20 pages'))
        self.assertEqual(self.check('one page'), (True, '1 pages'))
        self.assertEqual(self.check('% pages: 21'), (False, '21 pages'))
        self.assertEqual(self.check('\\undefinedcontrol'),
                         (False, 'does not compile: ! Undefined control sequence. l.12 \\undefinedcontrol'))
        self.assertEqual(self.check('% crash'), (False, 'does not compile: Emergency stop.'))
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
                           '--store', str(store), '--workflow', 'research', '--trace', str(temp / 'trace.jsonl')]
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

    def main(self, *extra, env=None, source=None):
        argv = [str(SCRIPT), str(source or self.problems), str(self.out), '--harness', str(self.harness),
                '--packages', str(self.dir), '--image', 'fixture', '--budget-hours', '1', *extra]
        settings = {'PATH': os.environ['PATH'], 'MODEL': 'fixture-model', 'BASE_URL': 'http://127.0.0.1:9',
                    'LOGPROBS': 'false', 'OPENAI_API_KEY': 'fixture'} if env is None else env
        with patch.dict(os.environ, settings, clear=True), patch.object(sys, 'argv', argv), \
             patch.object(fp, 'LATEX', str(FIXTURES / 'first_proof_latex.py')), patch.object(fp, 'MARGIN', 0), \
             patch.object(fp, 'HEARTBEAT', 0.001), \
             redirect_stdout(StringIO()) as output, redirect_stderr(StringIO()) as errors:
            fp.main()
        self.errors = errors.getvalue()
        return output.getvalue()

    def answer(self, name):
        return (self.out / f'{name}.tex').read_text(), \
            json.loads((self.out / 'records' / f'{name}.json').read_text())

    def test_only_accepted_proofs_are_submitted_and_everything_else_abstains(self):
        rejected = '% claim: proved\n% referees: accept reject\nA flawed proof.\n'
        partial = '% claim: partial\n% referees: accept partial\nThe even case.\n'
        accepted = '% claim: proved\n% referees: accept accept\n' + PROOF.split('\n', 1)[1]
        fixtures = {
            'a-proof': [lead(rejected), lead(accepted), lead(partial)],
            'b-partial': [lead(partial), None, lead(rejected, status='not_submitted')],
            'c-none': [lead('% claim: none\n'), lead('Proof without a claim line.'), None,
                       lead(verdicts('accept', 'failed')), lead(verdicts('accept', 'missing')),
                       lead(verdicts('accept', 'partial'))],
            'd-latex': [lead('% claim: proved\n% referees: accept accept\n\\undefinedcontrol\n'),
                        lead('% claim: proved\n% referees: accept accept\n% pages: 25\nLong.\n')],
        }
        for name, research in fixtures.items():
            (self.problems / f'{name}.tex').write_text(problem({'research': research}))
        (self.problems / 'notes.txt').write_text('not a problem')
        key = self.dir / 'key'
        key.write_text('fixture-key\n')
        env = {'PATH': os.environ['PATH'], 'API_KEY_FILE': str(key), 'BASE_URL': 'http://127.0.0.1:9'}
        printed = self.main('--leads', '3', '--parallel', '3', '--rounds', '1', '--', '--effort', 'low', env=env)
        self.assertEqual(sorted(printed.splitlines()),
                         ['a-proof: proved', 'b-partial: no solution', 'c-none: no solution', 'd-latex: no solution'])
        self.assertEqual(self.errors, '')

        text, record = self.answer('a-proof')
        statement = (self.problems / 'a-proof.tex').read_text().strip()
        self.assertIn(f'\\section*{{Problem}}\n{statement}\n\n{fp.THEOREMS}\\section*{{Solution}}', text)
        self.assertEqual(record['problem_latex'], '1 pages')
        self.assertIn('\\section*{Solution}\n% referees: accept accept\nWrite $n = 2k$', text)
        self.assertEqual(record['answer'], 'proved')
        self.assertTrue(record['chosen'].endswith('attempt-000002/candidate/Writeup.tex'), record['chosen'])
        candidates = record['rounds'][0]['candidates']
        self.assertEqual([c['verdicts'] for c in candidates if 'verdicts' in c],
                         [['accept', 'reject'], ['accept', 'accept']])
        self.assertEqual(candidates[0]['reports'], ['VERDICT: accept\nfixture report 1',
                                                    'VERDICT: reject\nfixture report 2'])
        self.assertNotIn('verdicts', candidates[2], 'a partial answer is never refereed')
        run = self.out / 'work/a-proof/run-1/round-1'
        argv = json.loads((run / 'research/argv.json').read_text())
        for expected in [['--workflow', 'research'], ['--agents', '3'], ['--base-url', 'http://127.0.0.1:9'],
                         ['--model', 'deepseek-flash'], ['--max-output-tokens', '65536'], ['--effort', 'low'],
                         ['--logprobs=true'], ['--api-key-file', str(key)]]:
            self.assertIn(expected, [argv[i:i + len(expected)] for i in range(len(argv))])
        referee = json.loads((run / 'referee-attempt-000001/argv.json').read_text())
        self.assertEqual(referee[referee.index('--workflow') + 1], 'referee')
        self.assertEqual(referee[referee.index('--agents') + 1], '2')
        self.assertEqual((run / 'referee-attempt-000002/template/Writeup.tex').read_text(), accepted)
        self.assertFalse((run / 'referee-attempt-000002/template/Reviews.md').exists())

        text, record = self.answer('b-partial')
        self.assertIn('No solution is submitted for this problem.', text)
        candidates = record['rounds'][0]['candidates']
        self.assertEqual([c['status'] for c in candidates], ['not_submitted', 'reported'])
        self.assertEqual(candidates[0]['verdicts'], ['accept', 'reject'])
        self.assertNotIn('verdicts', candidates[1])
        self.assertIsNone(record['answer'])

        text, record = self.answer('c-none')
        self.assertIn('No solution is submitted for this problem.', text)
        self.assertNotIn('A proof.', text.split('\\section*{Answer}')[1])
        self.assertEqual([c['verdicts'] for c in record['rounds'][0]['candidates']],
                         [['accept', 'reject'], ['accept', 'reject'], ['accept', 'partial']])
        self.assertIsNone(record['answer'])

        text, record = self.answer('d-latex')
        self.assertIn('No solution is submitted', text)
        candidates = record['rounds'][0]['candidates']
        self.assertEqual(candidates[1]['latex'], '25 pages')
        self.assertTrue(candidates[0]['latex'].startswith('does not compile: ! Undefined control'))
        self.assertFalse(any('verdicts' in c for c in candidates))

        summary = json.loads((self.out / 'summary.json').read_text())
        self.assertEqual([row['problem'] for row in summary], sorted(fixtures))
        progress = json.loads((self.out / 'progress.json').read_text())
        self.assertEqual(progress['status'], 'finished: 4 of 4 answers written, 1 proved')
        self.assertEqual(progress['problems']['d-latex'], 'no solution')
        self.assertRegex(progress['timestamp_utc'], r'^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$')
        self.assertFalse((self.out / 'progress.json.tmp').exists())
        tokens = [json.loads(line) for line in (self.out / 'tokens.jsonl').read_text().splitlines()]
        self.assertEqual(len(tokens), 3 + 3 + 6 + 2 + 4)
        a_proof = [t for t in tokens if t['problem'] == 'a-proof' and t['attempt'] == 'attempt-000001']
        self.assertEqual(a_proof, [{'problem': 'a-proof', 'round': 1, 'stage': 'research',
                                    'attempt': 'attempt-000001', 'ts_ms': 1001, 'request': 1,
                                    'input_tokens': 100, 'cached_input_tokens': 10, 'output_tokens': 20,
                                    'reasoning_tokens': 0, 'reasoning_chars': 8,
                                    'provider_usage': {'prompt_tokens': 100, 'completion_tokens': 20}, 'ms': 5}])
        b_lead = [t for t in tokens if t['problem'] == 'b-partial' and t['attempt'] == 'attempt-000002']
        self.assertIsNone(b_lead[0]['reasoning_chars'], 'a lead without a saved response')

        self.assertEqual((run / 'research/key').read_text(), 'fixture-key')

        # A rerun keeps existing answers and works again on a problem whose answer was removed.
        # The key file is read again, so a rotated key reaches the next run.
        key.write_text('rotated-key\n')
        (self.out / 'c-none.tex').unlink()
        self.assertEqual(self.main('--rounds', '1', '--', '--effort', 'low', env=env).splitlines(),
                         ['c-none: no solution'])
        self.assertEqual((self.out / 'work/c-none/run-2/round-1/research/key').read_text(), 'rotated-key')
        self.assertFalse((self.out / 'work/a-proof/run-2').exists())
        self.assertEqual(json.loads((self.out / 'progress.json').read_text())['problems']['a-proof'],
                         'answered earlier')

        # Flags after `--` replace the driver's defaults, and a failed research run is reported.
        (self.out / 'c-none.tex').unlink()
        (self.problems / 'c-none.tex').write_text(problem({'research': [], 'exit': 1}))
        self.main('--rounds', '1', '--', '--max-turns', '8', '--model', 'other', env=env)
        self.assertRegex(self.errors, r'c-none: research exited with 1, see .*/c-none/run-3/round-1/research/run.log')
        argv = json.loads((self.out / 'work/c-none/run-3/round-1/research/argv.json').read_text())
        self.assertEqual((argv.count('--max-turns'), argv.count('--model')), (1, 1))
        self.assertEqual(argv[-4:], ['--max-turns', '8', '--model', 'other'])

    def test_write_ups_for_a_problem_this_latex_cannot_compile_still_reach_the_referees(self):
        accepted = '% claim: proved\n% referees: accept accept\nA proof.\n'
        for name, preamble in [('e-absent', '\\usepackage{amsmath,absentpkg}'), ('f-broken', '\\brokenpreamble')]:
            statement = f'\\documentclass{{article}}\n{preamble}\n\\begin{{document}}\nShow it.\n\\end{{document}}'
            (self.problems / f'{name}.tex').write_text(problem({'research': [lead(accepted)]}, statement))
        printed = self.main('--leads', '1', '--rounds', '1')
        self.assertEqual(sorted(printed.splitlines()), ['e-absent: proved', 'f-broken: proved'])
        text, record = self.answer('e-absent')
        self.assertIn('\\usepackage{amsmath,absentpkg}', text, 'the answer keeps the problem as written')
        self.assertEqual(record['problem_latex'], '1 pages, without absentpkg')
        self.assertEqual(record['rounds'][0]['candidates'][0]['latex'], '1 pages')
        _, record = self.answer('f-broken')
        self.assertTrue(record['problem_latex'].startswith('does not compile: ! Undefined control sequence.'))
        self.assertEqual(record['rounds'][0]['candidates'][0]['latex'],
                         'not checked: the problem alone does not compile here')

    def test_unconfirmed_write_ups_are_revised_against_their_reports_while_time_remains(self):
        flawed = '% claim: proved\n% referees: accept reject\nA flawed proof.\n'
        broken = '% claim: proved\n% referees: accept accept\n\\undefinedcontrol\n'
        fixed = '% claim: proved\n% referees: accept accept\nA fixed proof.\n'
        fixtures = {
            'referees': {'research': [lead(flawed)], 'revisions': [[lead(fixed)]]},
            'latex': {'research': [lead(broken)], 'revisions': [[lead(flawed)], [lead(fixed)]]},
            'stuck': {'research': [None], 'revisions': [[None], [lead(flawed)]]},
        }
        source = self.dir / 'input.json'
        source.write_text(json.dumps({'problems': [{'id': name, 'latex': problem(fixture)}
                                                   for name, fixture in fixtures.items()]}))
        work = self.dir / 'scratch'
        printed = self.main('--leads', '1', '--work', str(work), source=source)
        self.assertEqual(sorted(printed.splitlines()), ['latex: proved', 'referees: proved', 'stuck: no solution'])
        self.assertTrue(all(name.endswith('.tex') or name in ('records', 'logs', 'summary.json', 'tokens.jsonl',
                                                              'progress.json')
                            for name in os.listdir(self.out)), os.listdir(self.out))

        text, record = self.answer('referees')
        self.assertIn('A fixed proof.', text)
        self.assertEqual([(r['round'], r['revised']) for r in record['rounds']], [(1, False), (2, True)])
        second = work / 'referees/run-1/round-2/template'
        self.assertEqual((second / 'Writeup.tex').read_text(), flawed)
        review = (second / 'Reviews.md').read_text()
        self.assertIn('## Referee 2\n\nVERDICT: reject\nfixture report 2\n', review)
        self.assertFalse((work / 'referees/run-1/round-1/template/Reviews.md').exists())

        _, record = self.answer('latex')
        self.assertEqual(len(record['rounds']), 3)
        self.assertIn('## LaTeX check', (work / 'latex/run-1/round-2/template/Reviews.md').read_text())
        self.assertIn('## Referee 1', (work / 'latex/run-1/round-3/template/Reviews.md').read_text())

        _, record = self.answer('stuck')
        self.assertEqual([r['revised'] for r in record['rounds']], [False, False, False])
        self.assertFalse((work / 'stuck/run-1/round-2/template/Reviews.md').exists())

        # Logs are copied out of a work directory elsewhere, model responses included.
        logs = self.out / 'logs/referees/run-1'
        for name in ['round-1/research/run.log', 'round-1/research/trace.jsonl', 'round-2/template/Reviews.md',
                     'round-1/research/store/pool-fixture/attempts/attempt-000001/response-0001.json',
                     'round-1/research/store/pool-fixture/attempts/attempt-000001/result.json',
                     'round-2/referee-attempt-000001/run.log']:
            self.assertTrue((logs / name).is_file(), name)
        self.assertEqual((logs / 'round-1/research/store/pool-fixture/attempts/attempt-000001/candidate/Writeup.tex')
                         .read_text(), flawed)

        # Without time for another round, the search stops after the first.
        for path in self.out.glob('*.tex'):
            path.unlink()
        with patch.object(fp, 'MIN_ROUND', 10 ** 9):
            printed = self.main('--leads', '1', '--work', str(work), source=source)
        self.assertEqual(sorted(printed.splitlines()),
                         ['latex: no solution', 'referees: no solution', 'stuck: no solution'])
        self.assertEqual(len(self.answer('latex')[1]['rounds']), 1)

    def test_without_a_round_limit_revisions_go_on_until_a_proof_or_a_failing_run(self):
        flawed = '% claim: proved\n% referees: accept reject\nA flawed proof.\n'
        fixed = '% claim: proved\n% referees: accept accept\nA fixed proof.\n'
        (self.problems / 'late.tex').write_text(
            problem({'research': [lead(flawed)], 'revisions': [[lead(flawed)], [lead(flawed)], [lead(fixed)]]}))
        # The fixture fails once its revisions run out, as a broken harness would.
        (self.problems / 'failing.tex').write_text(problem({'research': [lead(flawed)], 'revisions': []}))
        # With little time left, a round gets all of it rather than half.
        for min_round in (fp.MIN_ROUND, 2000):
            for path in self.out.glob('*.tex'):
                path.unlink()
            with self.subTest(min_round=min_round), patch.object(fp, 'MIN_ROUND', min_round):
                printed = self.main('--leads', '1', '--rounds', '0')
                self.assertEqual(sorted(printed.splitlines()), ['failing: no solution', 'late: proved'])
                text, record = self.answer('late')
                self.assertIn('A fixed proof.', text)
                self.assertEqual([r['revised'] for r in record['rounds']], [False, True, True, True])
                _, record = self.answer('failing')
                self.assertEqual([r['research_exit'] for r in record['rounds']], [0, 1])
                self.assertRegex(self.errors, r'failing: research exited with 1')

    def test_a_referee_panel_gives_each_model_one_referee_and_needs_every_model_to_accept(self):
        split = '% claim: proved\n% panel: m-a=accept m-b=reject m-c=accept\nA flawed proof.\n'
        agreed = '% claim: proved\n% panel: m-a=accept m-b=accept m-c=accept\nA proof.\n'
        silent = '% claim: proved\n% panel: m-a=accept m-b=missing m-c=accept\nA proof.\n'
        (self.problems / 'agree.tex').write_text(problem({'research': [lead(split), lead(agreed)]}))
        (self.problems / 'silent.tex').write_text(problem({'research': [lead(silent)]}))
        self.main('--referee-models', 'm-a,m-b,,m-c', '--rounds', '1')
        text, record = self.answer('agree')
        self.assertIn('A proof.', text)
        first, second = record['rounds'][0]['candidates']
        self.assertEqual(first['verdicts'], ['accept', 'reject', 'accept'])
        self.assertEqual(second['verdicts'], ['accept', 'accept', 'accept'])
        self.assertEqual(second['referee_models'], ['m-a', 'm-b', 'm-c'])
        self.assertEqual(second['referee_exit'], [0, 0, 0])
        referee = self.out / 'work/agree/run-1/round-1/referee-attempt-000002'
        for index, model in enumerate(['m-a', 'm-b', 'm-c'], 1):
            argv = json.loads((referee / f'model-{index}/argv.json').read_text())
            self.assertEqual((argv[argv.index('--model') + 1], argv[argv.index('--agents') + 1]), (model, '1'))
        # A model whose referee leaves no report rejects.
        text, record = self.answer('silent')
        self.assertIn('No solution is submitted', text)
        self.assertEqual(record['rounds'][0]['candidates'][0]['verdicts'], ['accept', 'reject', 'accept'])
        # A harness --model would override the panel.
        with self.assertRaises(SystemExit):
            self.main('--referee-models', 'm-a', '--', '--model', 'x')

    def test_a_stop_signal_answers_every_open_problem_at_once_and_stops_the_runs(self):
        # As at First Proof's timeout: one problem is done, two are running (one ignores
        # SIGTERM) and one has not started.
        for name, fixture in [('a-done', {'research': []}), ('b-slow', {'sleep': ['research']}),
                              ('c-stubborn', {'sleep': ['research'], 'stubborn': True}),
                              ('d-waiting', {'research': []})]:
            (self.problems / f'{name}.tex').write_text(problem(fixture))
        self.addCleanup(fp.STOPPING.clear)
        timer = threading.Timer(4, os.kill, (os.getpid(), signal.SIGTERM))
        started = time.monotonic()
        timer.start()
        with patch.object(fp, 'STOP_GRACE', 1):
            self.main('--parallel', '2', '--leads', '1')
        self.assertLess(time.monotonic() - started, 30)
        self.assertEqual(signal.getsignal(signal.SIGTERM), signal.SIG_DFL)
        self.assertFalse(fp.RUNNING)
        for name in ('a-done', 'b-slow', 'c-stubborn', 'd-waiting'):
            self.assertIn('No solution is submitted', self.answer(name)[0])
        self.assertTrue(self.answer('b-slow')[1]['error'].startswith('Stopped'), self.answer('b-slow')[1])
        self.assertEqual(self.answer('d-waiting')[1]['stopped'], 'waiting')
        self.assertTrue(json.loads((self.out / 'progress.json').read_text())['status'].startswith('finished: 4 of 4'))
        self.assertEqual(len(json.loads((self.out / 'summary.json').read_text())), 4)

    def test_inputs_and_credentials_are_checked_before_any_run(self):
        with self.assertRaises(SystemExit):
            self.main()
        (self.problems / 'p.tex').write_text(problem({'research': []}))
        bad = self.dir / 'bad.json'
        bad.write_text('{"problems": [{"id": "p"}]}')
        for extra, env, source in [(['--referees', '0'], None, None), (['--rounds', '-1'], None, None),
                                   ([], {'PATH': os.environ['PATH']}, None), ([], None, bad)]:
            with self.subTest(extra=extra, source=source), self.assertRaises(SystemExit):
                self.main(*extra, env=env, source=source)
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
