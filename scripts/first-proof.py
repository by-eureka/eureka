#!/usr/bin/env python3
"""Answer First Proof problems: write up, referee, revise, then submit or abstain.

    python3 scripts/first-proof.py PROBLEMS OUTPUT [options] [-- extra harness flags]

PROBLEMS is First Proof's input.json ({"problems": [{"id", "latex"}]}) or a
directory of `<id>.tex` statements. For each problem the script makes a Mathlib
template with the statement as Problem.tex and runs research leads. Every
write-up that claims a full proof, compiles and fits the page limit goes to
independent referees, which start without the author's conversation. When no
write-up is accepted and time remains, a new round of leads revises the most
promising one: a refereed proof against its reports, or else a partial result.
The answer in OUTPUT/<id>.tex restates the problem verbatim and then gives the
proof when every referee accepts it, and otherwise no solution. A partial
answer is never submitted: First Proof scores an acknowledged partial result
like a blank one, at best, and a wrong proof below it.

OUTPUT also gets records/<id>.json (every claim, check, verdict and report),
summary.json, tokens.jsonl (the token counts of every model response),
progress.json (a heartbeat) and the harness runs under work/, or their logs
under logs/ when --work is elsewhere. A rerun with the same OUTPUT keeps the
answers that exist. On SIGTERM, as when First Proof's timeout stops the
container, every open problem is answered with no solution at once, the running
harness runs are stopped, and the script writes its summary and exits.

Model settings come from the environment, as for scripts/run.sh: BASE_URL, MODEL,
DEEPSEEK_API_KEY or OPENAI_API_KEY (or API_KEY_FILE, read again for every harness
run), LOGPROBS, MAX_TURNS and MAX_OUTPUT_TOKENS. Each harness run gets one key,
named for BASE_URL: OPENAI_API_KEY for api.openai.com, DEEPSEEK_API_KEY otherwise.
The runtime comes from PACKAGES and IMAGE.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
import itertools
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import threading
import time
import urllib.parse

ROOT = Path(__file__).resolve().parents[1]
TEMPLATE = ROOT / 'examples/simple'
HARNESS = ROOT / 'harness/target/debug/harness'
PROBLEM, WRITEUP, REVIEWS = 'Problem.tex', 'Writeup.tex', 'Reviews.md'
CLAIM = re.compile(r'% claim:\s*(proved|partial|none)')
VERDICT = re.compile(r'VERDICT:\s*(accept|partial|reject)')
PROBLEM_ID = re.compile(r'[A-Za-z0-9][A-Za-z0-9._-]*')
PACKAGE = re.compile(r'\s*\\(?:usepackage|RequirePackage)\b')
CLASS = re.compile(r'\s*\\documentclass\b')
USEPACKAGE = re.compile(r'\\usepackage\s*(\[[^\]]*\])?\s*\{([^}]*)\}')
MISSING = re.compile(r"File `([^']+)\.sty' not found")
# Only full proofs are refereed and submitted. Partial results seed revisions.
CLAIMS = ('proved', 'partial')
RESEARCH_SHARE = 0.7    # of each round's time; the rest goes to referees
MIN_ROUND = 900         # seconds a revision round needs to be worth starting
MARGIN = 600            # seconds kept at the end of the budget for writing answers
GRACE = 300             # seconds the harness gets to save candidates after SIGTERM
STOP_GRACE = 20         # seconds running harnesses get when the batch itself is stopped
HEARTBEAT = 60          # seconds between progress.json updates
LATEX = 'pdflatex'
MAX_PAGES = 20
# A stop sees every harness started before it, and none starts after it.
LAUNCH, RUNNING, STOPPING = threading.Lock(), set(), threading.Event()


class Stopped(Exception):
    """The batch was stopped by a signal."""
SCRATCH = ('import Mathlib\n\n-- Scratch space for your own checks. It is not part of the answer and is never submitted.\n'
           'theorem eureka_scratch : True := trivial\n')
CONFIG = {'challenge_module': 'Proofs.Challenge', 'solution_module': 'Proofs.Solution',
          'theorem_names': ['eureka_scratch'],
          'permitted_axioms': ['propext', 'Quot.sound', 'Classical.choice']}
PREAMBLE = '\\documentclass{article}\n'
# Loaded after the problem's own preamble.
SUPPORT = '\\usepackage{amsmath,amssymb,amsthm}\n'
# Defined after the statement, since some problems define their theorems in the body.
# Separate counters avoid depending on the problem's theorem setup.
THEOREMS = r'''\makeatletter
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
    None: '\\section*{Answer}\nNo solution is submitted for this problem.\n',
}
REVIEW_HEADER = ('# Reviews of Writeup.tex\n\n'
                 'Writeup.tex holds an earlier write-up that was not confirmed. Check every point '
                 'below yourself. Fix what is wrong, keep what is right, and lower the claim if a '
                 'gap remains.\n')
PARTIAL_REVIEW = ('\n## Claim\n\nThe write-up claims a partial result, so it was not refereed: only a '
                  'complete proof is submitted. Check what it proves, then try to close what is '
                  'missing. If a gap remains, keep the claim partial.\n')


def first_line(text, pattern):
    match = pattern.fullmatch(text.split('\n', 1)[0].strip())
    return match and match.group(1)


def claim(writeup):
    """Mirror harness/src/writeup.rs: a claim other than none needs a body."""
    found = first_line(writeup, CLAIM)
    if found and found != 'none' and not writeup.partition('\n')[2].strip():
        return None
    return found


def load_problems(source):
    """First Proof's input.json, or a directory of <id>.tex files."""
    if source.is_file():
        problems = [(p['id'], p['latex']) for p in json.loads(source.read_text())['problems']]
    else:
        problems = [(path.stem, path.read_text()) for path in sorted(source.glob('*.tex'))]
    for name, _ in problems:
        if not PROBLEM_ID.fullmatch(name):
            raise ValueError(f'problem id {name!r} is not a safe file name')
    return problems


def split_writeup(writeup):
    """A write-up's preamble lines and its body. Models sometimes write a whole document anyway."""
    body = writeup.partition('\n')[2]
    head, body = split_document(body) if '\\begin{document}' in body else ('', body)
    lines = body.split('\n')
    lifted = [line for line in head.split('\n') if line.strip() and not CLASS.match(line)]
    lifted += [line for line in lines if PACKAGE.match(line)]
    body = '\n'.join(line for line in lines if not PACKAGE.match(line) and not CLASS.match(line))
    return ''.join(line + '\n' for line in lifted), body.strip() + '\n'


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
    lifted, body = split_writeup(writeup) if writeup else ('', '')
    theorems = THEOREMS if writeup else ''
    return (f'{preamble.rstrip()}\n{lifted}{SUPPORT}\\begin{{document}}\n\\section*{{Problem}}\n'
            f'{statement}\n\n{theorems}{HEADINGS[kind]}{body}\\end{{document}}\n')


def without_package(source, name):
    def keep(match):
        names = [n.strip() for n in match.group(2).split(',') if n.strip() not in ('', name)]
        return f'\\usepackage{match.group(1) or ""}{{{",".join(names)}}}' if names else ''
    return USEPACKAGE.sub(keep, source)


def checkable(statement, work):
    """The problem as this pdflatex compiles it, or None, and how the check went.

    A package missing here is left out of the check only. The answer keeps it, since the
    graders compile the problem as First Proof wrote it.
    """
    dropped = []
    while True:
        fits, result = check_latex(assemble(statement), work / f'try-{len(dropped)}')
        missing = MISSING.search(result)
        reduced = missing and without_package(statement, missing.group(1))
        if fits or not reduced or reduced == statement:
            break
        statement = reduced
        dropped.append(missing.group(1))
    return statement if fits else None, result + (f', without {", ".join(dropped)}' if dropped else '')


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
            # The first error and its context say what to fix.
            error = built.stdout[built.stdout.find('!'):] if '!' in built.stdout else built.stdout
            return False, 'does not compile: ' + ' '.join(error.split()[:60])
    pages = re.search(r'Output written on answer\.pdf \((\d+) pages?', built.stdout)
    if not pages:
        return False, 'pdflatex wrote no PDF'
    count = int(pages.group(1))
    return count <= MAX_PAGES, f'{count} pages'


def run_harness(command, log, seconds, env):
    with log.open('w') as output:
        with LAUNCH:
            if STOPPING.is_set():
                raise Stopped('the batch is stopping')
            child = subprocess.Popen(command, cwd=ROOT, stdout=output, stderr=subprocess.STDOUT, env=env)
            RUNNING.add(child)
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
        finally:
            RUNNING.discard(child)


def replace_text(path, text):
    """Write through a temporary file, so a reader or a kill never sees half a file."""
    temporary = path.with_name(path.name + '.tmp')
    temporary.write_text(text)
    temporary.replace(path)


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
        if kind in CLAIMS:
            found.append({'attempt': attempt, 'status': result['status'], 'claim': kind,
                          'writeup': str(path)})
    return sorted(found, key=lambda c: c['claim'] != 'proved')


def verdicts(store, referees):
    """Verdicts and reports. A missing, failed or unreadable report counts as a rejection."""
    reports = [result.get('note') or '' if result['status'] == 'reported' else ''
               for _, result in receipts(store)]
    found = [first_line(report, VERDICT) or 'reject' for report in reports]
    count = max(referees, len(found))
    return (found + ['reject'] * referees)[:count], reports


def reviews(candidate):
    """What the referees or the LaTeX check said, for a revision round."""
    if candidate['claim'] == 'partial':
        return REVIEW_HEADER + PARTIAL_REVIEW
    if 'verdicts' not in candidate:
        return f'{REVIEW_HEADER}\n## LaTeX check\n\nThe answer was not refereed: it {candidate["latex"]}.\n'
    parts = [REVIEW_HEADER]
    for number, report in enumerate(candidate['reports'], 1):
        parts.append(f'\n## Referee {number}\n\n{report.strip() or "(no report)"}\n')
    return ''.join(parts)


def most_promising(candidates):
    """The write-up to revise: full proofs first, then refereed ones, then the fewest rejections."""
    def rank(candidate):
        rejections = candidate.get('verdicts', []).count('reject')
        return candidate['claim'] != 'proved', 'verdicts' not in candidate, rejections
    return min(candidates, key=rank, default=None)


def make_template(statement, path, writeup='', review=None):
    (path / 'Proofs').mkdir(parents=True)
    for name in ('lakefile.toml', 'lake-manifest.json', 'lean-toolchain', 'Proofs.lean'):
        shutil.copy2(TEMPLATE / name, path / name)
    for module in ('Challenge', 'Solution'):
        (path / 'Proofs' / f'{module}.lean').write_text(SCRATCH)
    (path / 'config.json').write_text(json.dumps(CONFIG, indent=2) + '\n')
    (path / PROBLEM).write_text(statement)
    (path / WRITEUP).write_text(writeup)
    if review is not None:
        (path / REVIEWS).write_text(review)


def response_details(response):
    """Reasoning text and the provider's own usage report from a saved response.

    Some providers count reasoning only inside output tokens, so its length is
    measured from the text. The chat wire keeps the provider's report as
    provider_usage; the Responses wire reports usage as the provider does.
    """
    try:
        saved = json.loads(Path(response).read_text())
        items, terminal = saved['items'], saved.get('response') or {}
    except (OSError, ValueError, KeyError, TypeError):
        return {'reasoning_chars': None, 'provider_usage': None}
    chars = sum(len(part.get('text', '')) for item in items if item.get('type') == 'reasoning'
                for part in item.get('content') or [])
    return {'reasoning_chars': chars, 'provider_usage': terminal.get('provider_usage', terminal.get('usage'))}


def model_env(env):
    """Give the harness one API key, under the name the swarm harness reads for BASE_URL:
    OPENAI_API_KEY for api.openai.com and DEEPSEEK_API_KEY for every other provider.
    API_KEY_FILE comes first and is read for every harness run, so a long batch can use
    rotating short-term keys. Otherwise either variable is accepted."""
    env = dict(env)
    openai = urllib.parse.urlsplit(env.get('BASE_URL') or '').hostname == 'api.openai.com'
    if env.get('API_KEY_FILE'):
        key = Path(env['API_KEY_FILE']).read_text().strip()
    elif openai:
        key = env.get('OPENAI_API_KEY')
    else:
        key = env.get('DEEPSEEK_API_KEY') or env.get('OPENAI_API_KEY')
    # A key for one provider never reaches another.
    env.pop('DEEPSEEK_API_KEY', None)
    env.pop('OPENAI_API_KEY', None)
    if key:
        env['OPENAI_API_KEY' if openai else 'DEEPSEEK_API_KEY'] = key
    return env


def now_utc():
    return datetime.now(timezone.utc).strftime('%Y-%m-%dT%H:%M:%SZ')


class Pipeline:
    def __init__(self, args, env, problems, end):
        self.args, self.env, self.end = args, env, end
        self.output, self.work = args.output, args.work
        self.lock = threading.Lock()
        self.problems = problems
        self.status = {name: 'waiting' for name, _ in problems}
        self.unstarted = len(problems)

    def command(self, template, store, workflow, agents, model=None):
        command = [str(self.args.harness), '--template', str(template), '--store', str(store),
                   '--workflow', workflow, '--agents', str(agents),
                   '--packages', str(self.args.packages), '--image', self.args.image,
                   '--beam-skill', str(ROOT / 'lean-beam/skills/lean-beam'),
                   '--trace', str(store.parent / 'trace.jsonl'),
                   '--dont-give-up', '--capture-requests',
                   '--logprobs=' + self.env.get('LOGPROBS', 'true')]
        defaults = {'--model': model or self.env.get('MODEL', 'deepseek-flash'),
                    '--max-turns': self.env.get('MAX_TURNS', '200'),
                    '--max-output-tokens': self.env.get('MAX_OUTPUT_TOKENS', '65536'),
                    '--base-url': self.env.get('BASE_URL'),
                    # Read again before every model request, for keys replaced during a run.
                    '--api-key-file': self.env.get('API_KEY_FILE')}
        # A flag given after `--` replaces the default; the harness rejects repeated flags.
        for flag, value in defaults.items():
            if value and flag not in self.args.harness_args:
                command += [flag, value]
        return command + self.args.harness_args

    def run(self, workflow, template, work, agents, until, labels, model=None):
        store = work / 'store'
        store.mkdir(parents=True)
        code = run_harness(self.command(template, store, workflow, agents, model), work / 'run.log',
                           until - time.monotonic(), model_env(self.env))
        self.log_tokens(work / 'trace.jsonl', {**labels, 'stage': workflow})
        return store, code

    def log_tokens(self, trace, labels):
        """Append one line per model response, as First Proof asks."""
        lines = []
        for line in trace.read_text().splitlines() if trace.is_file() else []:
            event = json.loads(line)
            if event['event'] == 'model':
                lines.append(json.dumps({
                    **labels, 'attempt': event['attempt'], 'ts_ms': event['ts_ms'],
                    'request': event.get('request_number'), **event.get('usage', {}),
                    **response_details(event.get('response') or ''), 'ms': event.get('ms')}) + '\n')
        with self.lock, (self.output / 'tokens.jsonl').open('a') as log:
            log.writelines(lines)

    def referee(self, name, statement, checked, directory, number, candidate, until):
        """Check the answer as it would be submitted, then ask fresh referees."""
        writeup = Path(candidate['writeup']).read_text()
        if checked is None:
            candidate['latex'] = 'not checked: the problem alone does not compile here'
        else:
            answer = assemble(checked, writeup, candidate['claim'])
            fits, candidate['latex'] = check_latex(answer, directory / f'latex-{candidate["attempt"]}')
            if not fits:
                return False
        referee = directory / f'referee-{candidate["attempt"]}'
        labels = {'problem': name, 'round': number}
        if self.args.referee_models:
            # One referee per model, all at once: different models miss different errors.
            def panel(index, model):
                work = referee / f'model-{index}'
                make_template(statement, work / 'template', writeup)
                store, code = self.run('referee', work / 'template', work, 1, until, {**labels, 'model': model}, model)
                return verdicts(store, 1), code
            models = self.args.referee_models
            with ThreadPoolExecutor(len(models)) as pool:
                runs = list(pool.map(panel, range(1, len(models) + 1), models))
            candidate['verdicts'] = [verdict for (found, _), _ in runs for verdict in found]
            candidate['reports'] = [report for (_, reports), _ in runs for report in reports]
            candidate['referee_exit'] = [code for _, code in runs]
            candidate['referee_models'] = models
        else:
            make_template(statement, referee / 'template', writeup)
            reports, candidate['referee_exit'] = self.run(
                'referee', referee / 'template', referee, self.args.referees, until, labels)
            candidate['verdicts'], candidate['reports'] = verdicts(reports, self.args.referees)
        return set(candidate['verdicts']) == {'accept'}

    def search(self, name, statement, work, until):
        """Return the record and the chosen candidate, or None to abstain."""
        record = {'problem': name, 'rounds': []}
        checked, record['problem_latex'] = checkable(statement, work / 'latex-problem')
        revise = None
        # With --rounds 0, rounds go on until the problem's time runs out.
        for number in range(1, self.args.rounds + 1) if self.args.rounds else itertools.count(1):
            start = time.monotonic()
            if number > 1 and until - start < MIN_ROUND:
                break
            # Each round gets an equal share of what is left. Without a round limit,
            # a round gets half, or all of it when that leaves too little for another.
            left = (self.args.rounds - number + 1 if self.args.rounds
                    else 2 if until - start >= 2 * MIN_ROUND else 1)
            finish = start + (until - start) / left
            directory = work / f'round-{number}'
            self.status[name] = f'round {number}: research'
            template = directory / 'template'
            make_template(statement, template, *(revise or ('', None)))
            store, code = self.run('research', template, directory / 'research', self.args.leads,
                                   start + (finish - start) * RESEARCH_SHARE,
                                   {'problem': name, 'round': number})
            candidates = writeups(store)
            record['rounds'].append({'round': number, 'research_exit': code,
                                     'revised': revise is not None, 'candidates': candidates})
            if code not in (0, 124) and not candidates:
                print(f'{name}: research exited with {code}, see {directory / "research/run.log"}',
                      file=sys.stderr, flush=True)
                # Without a round limit, a failing harness would only fail again until the deadline.
                if not self.args.rounds:
                    break
            self.status[name] = f'round {number}: referees'
            proofs = [candidate for candidate in candidates if candidate['claim'] == 'proved']
            for i, candidate in enumerate(proofs):
                share = (finish - time.monotonic()) / (len(proofs) - i)
                if self.referee(name, statement, checked, directory, number, candidate, time.monotonic() + share):
                    return record, candidate
            best = most_promising(candidates)
            revise = best and (Path(best['writeup']).read_text(), reviews(best))
        return record, None

    def solve(self, name, statement, until):
        answer = self.output / f'{name}.tex'
        records = self.output / 'records'
        if answer.is_file():
            self.status[name] = 'answered earlier'
            return json.loads((records / f'{name}.json').read_text())
        number = 1
        while (self.work / name / f'run-{number}').exists():
            number += 1
        run = self.work / name / f'run-{number}'
        try:
            record, chosen = self.search(name, statement, run, until)
        except Exception as error:  # A blank answer is always safe to submit.
            record, chosen = {'problem': name, 'error': f'{type(error).__name__}: {error}'}, None
            print(f'{name}: {record["error"]}', file=sys.stderr, flush=True)
        record['answer'] = chosen and chosen['claim']
        record['chosen'] = chosen and chosen['writeup']
        if chosen:
            text = assemble(statement, Path(chosen['writeup']).read_text(), chosen['claim'])
        else:
            text = assemble(statement)
        with self.lock:
            self.write(name, record, text)
        print(f'{name}: {self.status[name]}', flush=True)
        if self.args.logs:
            keep_logs(run, self.args.logs / name / f'run-{number}')
        return record

    def write(self, name, record, text):
        """The record, then the answer: an existing answer means the problem is done."""
        records = self.output / 'records'
        records.mkdir(parents=True, exist_ok=True)
        replace_text(records / f'{name}.json', json.dumps(record, indent=2) + '\n')
        replace_text(self.output / f'{name}.tex', text)
        self.status[name] = record['answer'] or 'no solution'

    def stop(self, signum, frame):
        """Answer every open problem with no solution at once, then stop the running harnesses."""
        signal.signal(signum, signal.SIG_IGN)
        with LAUNCH:
            STOPPING.set()
            children = list(RUNNING)
        with self.lock:
            for name, statement in self.problems:
                if not (self.output / f'{name}.tex').is_file():
                    self.write(name, {'problem': name, 'answer': None, 'chosen': None,
                                      'stopped': self.status[name]}, assemble(statement))
        for child in children:
            child.terminate()
        deadline = time.monotonic() + STOP_GRACE
        for child in children:
            try:
                child.wait(timeout=max(deadline - time.monotonic(), 0))
            except subprocess.TimeoutExpired:
                child.kill()
        raise Stopped(f'signal {signum}')

    def start(self, problem):
        """Give each problem an equal share of the time left when it starts."""
        with self.lock:
            now = time.monotonic()
            share = (self.end - now) * self.args.parallel / max(self.unstarted, self.args.parallel)
            self.unstarted -= 1
            self.status[problem[0]] = 'started'
        return self.solve(*problem, min(self.end, now + share))

    def progress(self, started, final=False):
        statuses = list(self.status.values())
        done = sum(s in ('proved', 'no solution', 'answered earlier') for s in statuses)
        report = {'timestamp_utc': now_utc(),
                  'status': (f'{"finished" if final else "running"}: {done} of {len(statuses)} '
                             f'answers written, {statuses.count("proved")} proved'),
                  'elapsed_hours': round((time.monotonic() - started) / 3600, 3),
                  'remaining_hours': round(max(self.end - time.monotonic(), 0) / 3600, 3),
                  'problems': dict(self.status)}
        replace_text(self.output / 'progress.json', json.dumps(report, indent=2) + '\n')

    def heartbeat(self, started, stop):
        while not stop.wait(HEARTBEAT):
            self.progress(started)


def keep_logs(run, logs):
    """Copy what explains a run: logs, traces, receipts, write-ups, reviews and model responses."""
    for path in sorted(run.rglob('*')):
        if path.is_file() and (path.name in ('run.log', 'trace.jsonl', 'result.json', WRITEUP, REVIEWS)
                               or re.fullmatch(r'response-\d+\.json', path.name)):
            target = logs / path.relative_to(run)
            target.parent.mkdir(parents=True, exist_ok=True)
            # Without the attempt's private modes, so whoever collects the output can read it.
            shutil.copyfile(path, target)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter,
                                     usage='%(prog)s [options] problems output [-- harness flags]')
    parser.add_argument('problems', type=Path, help="First Proof's input.json or a directory of <id>.tex")
    parser.add_argument('output', type=Path)
    parser.add_argument('--work', type=Path, help='where harness runs go (default OUTPUT/work); '
                        'their logs are then copied to OUTPUT/logs')
    parser.add_argument('--leads', type=int, default=2)
    parser.add_argument('--referees', type=int, default=2)
    parser.add_argument('--referee-models', type=lambda text: [model for model in text.split(',') if model],
                        default=[], help='comma-separated models, one referee each, instead of '
                        '--referees referees with MODEL')
    parser.add_argument('--rounds', type=int, default=3, help='research rounds per problem, revisions included; '
                        '0 keeps revising until the time for the problem runs out')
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
    started = time.monotonic()
    try:
        problems = load_problems(args.problems)
    except (OSError, ValueError, KeyError, TypeError) as error:
        parser.error(f'cannot read problems from {args.problems}: {error}')
    if not problems:
        parser.error(f'no problems in {args.problems}')
    if min(args.leads, args.referees, args.parallel) < 1 or args.rounds < 0:
        parser.error('--leads, --referees and --parallel must be positive, and --rounds not negative')
    if args.referee_models and '--model' in args.harness_args:
        parser.error('--referee-models picks the referee models, so do not pass --model after --')
    env = dict(os.environ)
    keys = model_env(env).keys() & {'DEEPSEEK_API_KEY', 'OPENAI_API_KEY'}
    if not (keys or '--no-bearer-auth' in args.harness_args):
        parser.error('set DEEPSEEK_API_KEY, OPENAI_API_KEY or API_KEY_FILE, or pass -- --no-bearer-auth')
    args.output = args.output.resolve()
    args.logs = args.work and args.output / 'logs'
    args.work = (args.work or args.output / 'work').resolve()
    args.packages = args.packages.resolve()
    args.output.mkdir(parents=True, exist_ok=True)
    pipeline = Pipeline(args, env, problems, started + args.budget_hours * 3600 - MARGIN)
    pipeline.progress(started)
    stop = threading.Event()
    beat = threading.Thread(target=pipeline.heartbeat, args=(started, stop), daemon=True)
    beat.start()
    previous = signal.signal(signal.SIGTERM, pipeline.stop)
    try:
        with ThreadPoolExecutor(args.parallel) as pool:
            records = list(pool.map(pipeline.start, problems))
    except Stopped:
        records = [json.loads((args.output / 'records' / f'{name}.json').read_text()) for name, _ in problems]
    finally:
        signal.signal(signal.SIGTERM, previous)
    stop.set()
    beat.join()
    pipeline.progress(started, final=True)
    (args.output / 'summary.json').write_text(json.dumps(records, indent=2) + '\n')


if __name__ == '__main__':
    main()
