#!/usr/bin/env python3
"""Answer First Proof problems: write up, referee, then submit or abstain.

    python3 scripts/first-proof.py problems runs/batch4 [-- extra harness flags]

`problems` holds one LaTeX statement per problem, named `<id>.tex`. For each
problem the script makes a Mathlib template with the statement as Problem.tex
and runs research leads. Every write-up that claims a proof or a partial result,
compiles and fits the page limit goes to independent referees, which start
without the author's conversation. The answer in `answers/<id>.tex` restates the
problem verbatim and then gives:

- the proof, when every referee accepts a write-up that claims a full proof;
- otherwise a partial solution, labelled as such, when every referee confirms it;
- otherwise no solution. A wrong proof scores below a blank answer.

`answers/<id>.json` records each claim, check and verdict. A rerun with the same
output directory keeps the answers that already exist.

Model settings come from the environment, as for scripts/run.sh: BASE_URL, MODEL,
DEEPSEEK_API_KEY or OPENAI_API_KEY (or API_KEY_FILE), LOGPROBS, MAX_TURNS and
MAX_OUTPUT_TOKENS. The runtime comes from PACKAGES and IMAGE.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
TEMPLATE = ROOT / 'examples/simple'
HARNESS = ROOT / 'harness/target/debug/harness'
PROBLEM, WRITEUP = 'Problem.tex', 'Writeup.tex'
CLAIM = re.compile(r'% claim:\s*(proved|partial|none)')
VERDICT = re.compile(r'VERDICT:\s*(accept|partial|reject)')
# Proved write-ups are refereed first, and a confirmed full proof beats any partial one.
ACCEPTED = {'proved': {'accept'}, 'partial': {'accept', 'partial'}}
RESEARCH_SHARE = 0.7    # of each problem's time; the rest goes to referees
MARGIN = 600            # seconds kept at the end of the budget for writing answers
GRACE = 300             # seconds the harness gets to save candidates after SIGTERM
LATEX = 'pdflatex'
MAX_PAGES = 20
SCRATCH = ('import Mathlib\n\n-- Scratch space for checking lemmas. Nothing here is verified.\n'
           'theorem eureka_scratch : True := trivial\n')
CONFIG = {'challenge_module': 'Proofs.Challenge', 'solution_module': 'Proofs.Solution',
          'theorem_names': ['eureka_scratch'],
          'permitted_axioms': ['propext', 'Quot.sound', 'Classical.choice']}
PREAMBLE = '\\documentclass{article}\n'
# Loaded after the problem's own preamble. Separate counters avoid depending on its theorem setup.
SUPPORT = r'''\usepackage{amsmath,amssymb,amsthm}
\makeatletter
\@ifundefined{theorem}{\newtheorem{theorem}{Theorem}}{}
\@ifundefined{lemma}{\newtheorem{lemma}{Lemma}}{}
\@ifundefined{proposition}{\newtheorem{proposition}{Proposition}}{}
\@ifundefined{corollary}{\newtheorem{corollary}{Corollary}}{}
\@ifundefined{definition}{\newtheorem{definition}{Definition}}{}
\@ifundefined{remark}{\newtheorem{remark}{Remark}}{}
\makeatother
'''
HEADINGS = {
    'proved': '\\section*{Solution}\n',
    'partial': ('\\section*{Partial solution}\n\\noindent\\textbf{This is a partial solution.} '
                'It does not prove the full statement. What is proved and what remains open is '
                'stated below.\n\n'),
    None: '\\section*{Answer}\nNo solution is submitted for this problem.\n',
}


def first_line(text, pattern):
    match = pattern.fullmatch(text.split('\n', 1)[0].strip())
    return match and match.group(1)


def claim(writeup):
    """Mirror harness/src/writeup.rs: a claim other than none needs a body."""
    found = first_line(writeup, CLAIM)
    if found and found != 'none' and not writeup.partition('\n')[2].strip():
        return None
    return found


def split_document(source):
    begin = source.find('\\begin{document}')
    if begin < 0:
        return PREAMBLE, source.strip()
    end = source.find('\\end{document}', begin)
    if end < 0:
        end = len(source)
    return source[:begin], source[begin + len('\\begin{document}'):end].strip()


def assemble(problem, writeup=None, kind=None):
    preamble, statement = split_document(problem)
    body = writeup.partition('\n')[2].strip() + '\n' if writeup else ''
    return (f'{preamble.rstrip()}\n{SUPPORT}\\begin{{document}}\n\\section*{{Problem}}\n'
            f'{statement}\n\n{HEADINGS[kind]}{body}\\end{{document}}\n')


def check_latex(source, work):
    """Compile twice when pdflatex is installed and keep the answer within the page limit."""
    latex = shutil.which(LATEX)
    if latex is None:
        return True, 'not compiled: pdflatex not found'
    work.mkdir(parents=True)
    (work / 'answer.tex').write_text(source)
    for _ in range(2):
        built = subprocess.run([latex, '-interaction=nonstopmode', '-halt-on-error', 'answer.tex'],
                               cwd=work, capture_output=True, text=True, timeout=300)
        if built.returncode:
            return False, 'does not compile: ' + ' '.join(built.stdout.split()[-30:])
    pages = re.search(r'Output written on answer\.pdf \((\d+) pages?', built.stdout)
    if not pages:
        return False, 'pdflatex wrote no PDF'
    count = int(pages.group(1))
    return count <= MAX_PAGES, f'{count} pages'


def run_harness(command, log, seconds, env):
    with log.open('w') as output:
        child = subprocess.Popen(command, cwd=ROOT, stdout=output, stderr=subprocess.STDOUT, env=env)
        try:
            return child.wait(timeout=max(seconds, 1))
        except subprocess.TimeoutExpired:
            child.terminate()  # The harness stops its sandboxes and saves candidates.
            try:
                child.wait(timeout=GRACE)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()
            return 124


def receipts(store):
    for path in sorted(store.glob('pool-*/attempts/attempt-*/result.json')):
        yield path.parent.name, json.loads(path.read_text())


def writeups(store):
    """Claimed write-ups, full proofs first. A lead stopped by the budget still counts."""
    found = []
    for attempt, result in receipts(store):
        candidate = result.get('candidate')
        path = Path(candidate) / WRITEUP if candidate else None
        kind = claim(path.read_text()) if path and path.is_file() else None
        if kind in ACCEPTED:
            found.append({'attempt': attempt, 'status': result['status'], 'claim': kind,
                          'writeup': str(path)})
    return sorted(found, key=lambda c: c['claim'] != 'proved')


def verdicts(store, referees):
    """A missing, failed or unreadable referee report counts as a rejection."""
    found = [first_line(result.get('note') or '', VERDICT) or 'reject'
             if result['status'] == 'reported' else 'reject' for _, result in receipts(store)]
    return (found + ['reject'] * referees)[:max(referees, len(found))]


def make_template(problem, path):
    (path / 'Proofs').mkdir(parents=True)
    for name in ('lakefile.toml', 'lake-manifest.json', 'lean-toolchain', 'Proofs.lean'):
        shutil.copy2(TEMPLATE / name, path / name)
    for module in ('Challenge', 'Solution'):
        (path / 'Proofs' / f'{module}.lean').write_text(SCRATCH)
    (path / 'config.json').write_text(json.dumps(CONFIG, indent=2) + '\n')
    shutil.copy2(problem, path / PROBLEM)
    (path / WRITEUP).write_text('')


class Pipeline:
    def __init__(self, args, env):
        self.args, self.env = args, env
        self.answers = args.output / 'answers'

    def command(self, template, store, workflow, agents):
        command = [str(self.args.harness), '--template', str(template), '--store', str(store),
                   '--workflow', workflow, '--agents', str(agents),
                   '--packages', str(self.args.packages), '--image', self.args.image,
                   '--beam-skill', str(ROOT / 'lean-beam/skills/lean-beam'),
                   '--trace', str(store.parent / 'trace.jsonl'),
                   '--dont-give-up', '--capture-requests',
                   '--logprobs=' + self.env.get('LOGPROBS', 'true')]
        defaults = {'--model': self.env.get('MODEL', 'deepseek-flash'),
                    '--max-turns': self.env.get('MAX_TURNS', '200'),
                    '--max-output-tokens': self.env.get('MAX_OUTPUT_TOKENS', '200000'),
                    '--base-url': self.env.get('BASE_URL')}
        # A flag given after `--` replaces the default; the harness rejects repeated flags.
        for flag, value in defaults.items():
            if value and flag not in self.args.harness_args:
                command += [flag, value]
        return command + self.args.harness_args

    def run(self, workflow, template, work, agents, until):
        store = work / 'store'
        store.mkdir(parents=True)
        code = run_harness(self.command(template, store, workflow, agents), work / 'run.log',
                           until - time.monotonic(), self.env)
        return store, code

    def search(self, problem, work, until):
        """Return the record and the chosen candidate, or None to abstain."""
        template = work / 'template'
        make_template(problem, template)
        start = time.monotonic()
        store, code = self.run('research', template, work / 'research',
                               self.args.leads, start + (until - start) * RESEARCH_SHARE)
        record = {'problem': problem.stem, 'research_exit': code, 'candidates': writeups(store)}
        if code == 1:
            print(f'{problem.stem}: research run failed, see {work / "research/run.log"}', file=sys.stderr, flush=True)
        for i, candidate in enumerate(record['candidates']):
            writeup = Path(candidate['writeup']).read_text()
            answer = assemble(problem.read_text(), writeup, candidate['claim'])
            fits, candidate['latex'] = check_latex(answer, work / f'latex-{candidate["attempt"]}')
            if not fits:
                continue
            referee = work / f'referee-{candidate["attempt"]}'
            shutil.copytree(template, referee / 'template')
            (referee / 'template' / WRITEUP).write_text(writeup)
            share = (until - time.monotonic()) / (len(record['candidates']) - i)
            reports, candidate['referee_exit'] = self.run(
                'referee', referee / 'template', referee, self.args.referees, time.monotonic() + share)
            candidate['verdicts'] = verdicts(reports, self.args.referees)
            if set(candidate['verdicts']) <= ACCEPTED[candidate['claim']]:
                return record, candidate
        return record, None

    def solve(self, problem, until):
        name = problem.stem
        if (self.answers / f'{name}.tex').is_file():
            return json.loads((self.answers / f'{name}.json').read_text())
        number = 1
        while (self.args.output / 'problems' / name / f'run-{number}').exists():
            number += 1
        try:
            record, chosen = self.search(problem, self.args.output / 'problems' / name / f'run-{number}', until)
        except Exception as error:  # A blank answer is always safe to submit.
            record, chosen = {'problem': name, 'error': f'{type(error).__name__}: {error}'}, None
            print(f'{name}: {record["error"]}', file=sys.stderr, flush=True)
        record['answer'] = chosen and chosen['claim']
        record['chosen'] = chosen and chosen['attempt']
        self.answers.mkdir(parents=True, exist_ok=True)
        if chosen:
            text = assemble(problem.read_text(), Path(chosen['writeup']).read_text(), chosen['claim'])
        else:
            text = assemble(problem.read_text())
        (self.answers / f'{name}.json').write_text(json.dumps(record, indent=2) + '\n')
        (self.answers / f'{name}.tex').write_text(text)
        print(f'{name}: {record["answer"] or "no solution"}', flush=True)
        return record


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter,
                                     usage='%(prog)s [options] problems output [-- harness flags]')
    parser.add_argument('problems', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--leads', type=int, default=2)
    parser.add_argument('--referees', type=int, default=2)
    parser.add_argument('--parallel', type=int, default=2, help='problems worked on at once')
    parser.add_argument('--budget-hours', type=float, default=24)
    parser.add_argument('--harness', type=Path, default=HARNESS)
    parser.add_argument('--packages', type=Path, default=Path(os.environ.get('PACKAGES', ROOT / 'lean-packages-dev')))
    parser.add_argument('--image', default=os.environ.get('IMAGE', os.environ.get('BEAM_IMAGE', 'eureka-lean:dev')))
    # Split by hand: argparse versions differ on positionals followed by `--`.
    argv = sys.argv[1:]
    split = argv.index('--') if '--' in argv else len(argv)
    args = parser.parse_args(argv[:split])
    args.harness_args = argv[split + 1:]
    problems = sorted(args.problems.glob('*.tex'))
    if not problems:
        parser.error(f'no <id>.tex problems in {args.problems}')
    if min(args.leads, args.referees, args.parallel) < 1:
        parser.error('--leads, --referees and --parallel must be positive')
    env = dict(os.environ)
    if env.get('API_KEY_FILE'):
        env['DEEPSEEK_API_KEY'] = Path(env['API_KEY_FILE']).read_text().strip()
    if not (env.get('DEEPSEEK_API_KEY') or env.get('OPENAI_API_KEY') or '--no-bearer-auth' in args.harness_args):
        parser.error('set DEEPSEEK_API_KEY, OPENAI_API_KEY or API_KEY_FILE, or pass -- --no-bearer-auth')
    args.output = args.output.resolve()
    args.packages = args.packages.resolve()
    pipeline = Pipeline(args, env)
    end = time.monotonic() + args.budget_hours * 3600 - MARGIN
    share = (end - time.monotonic()) * args.parallel / len(problems)
    # Each problem gets an equal share from when it starts, never past the overall budget.
    with ThreadPoolExecutor(args.parallel) as pool:
        records = list(pool.map(lambda p: pipeline.solve(p, min(end, time.monotonic() + share)), problems))
    (args.output / 'summary.json').write_text(json.dumps(records, indent=2) + '\n')


if __name__ == '__main__':
    main()
