#!/usr/bin/env python3
"""Ask the model for whole texts, next to the swarm. firstproof-run.sh calls this for DEFINITIONS=1 and ONESHOT=N.

    firstproof-ask.py define --questions DIR --out DIR --base-url URL --api-key-file FILE --model ID
    firstproof-ask.py answer --questions DIR --out DIR --base-url URL --api-key-file FILE --model ID --samples N

"define" writes OUT/<question>.md, a note with the exact definitions behind the terms in a question. Pass OUT to
the swarm as --references.

"answer" is for questions the swarm cannot prove. Each sample is one reply that has to hold a whole article. It is
accepted only if it compiles offline, has at most 20 pages, and eight separate referee sessions in a row accept it.
The first vote against it ends the sample. Then two critics are told that it contains a fatal error and look for it.
Three checkers judge what a critic reports, and two of them are enough to turn the article down. Lean checks none of
this. OUT/accepted gets the first accepted article of each question, which also ends its sampling. With --notes DIR the
author and the readers also get the notes. At most --jobs samples run at once. After two hours a local server that has
fewer than 64 requests gets more of them.

Repeat the command to resume. It keeps every finished reply and vote.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request

PROMPTS = Path(__file__).resolve().parents[1] / 'examples/firstproof'
BLANK = (PROMPTS / 'blank.tex').read_text()
PREAMBLE = BLANK[:BLANK.index('No solution claimed.')].strip()
REPAIRS = 5
CRITICS, CHECKERS = 2, 3
ROOM, EXTRA = 64, 40
REPAIR = '''This LaTeX document fails an offline check. Fix only what the log reports. Change no mathematics, load no \
packages beyond the ones in the preamble below, and stay within 20 pages. Reply with the whole document and nothing else.

{preamble}

<log>
{log}
</log>

<document>
{article}
</document>
'''
# The harness compiles its articles in the same sandbox, see harness/src/swarm/latex/writeup/tex.rs.
BUILD = '''
/tectonic --untrusted --only-cached --keep-logs -o . /in/main.tex >&2
/usr/bin/cat main.log >&2
printf '\\n=== PDF ===\\n' >&2
/usr/bin/pdfinfo main.pdf >&2
'''
SHARED = ['/usr/bin', '/usr/lib', '/usr/lib64', '/lib64', '/usr/share/fontconfig', '/usr/share/fonts', '/etc/fonts',
          '/etc/ssl/certs/ca-certificates.crt']
WARNINGS = ['missing character:', 'undefined references', 'undefined citations', 'multiply-defined labels']


def fill(template, **parts):
    """Insert every part in one pass, so that braces inside a question or an article stay as they are."""
    return re.sub(r'\{(\w+)\}', lambda m: parts.get(m[1], m[0]), template)


def save(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    part = path.with_name(f'.{path.name}.part')
    part.write_text(text)
    part.replace(path)


def say(*words):
    print(time.strftime('%FT%TZ', time.gmtime()), *words, flush=True)


class Model:
    def __init__(self, args):
        self.args = args
        self.local = urllib.parse.urlsplit(args.base_url).hostname in ('127.0.0.1', 'localhost')
        self.open = urllib.request.build_opener(*[urllib.request.ProxyHandler({})] * self.local).open

    def load(self):
        """How many requests the local server has, or None if it does not say."""
        url = urllib.parse.urljoin(self.args.base_url, '/v1/loads')
        key = self.args.api_key_file.read_text().strip()
        try:
            with self.open(urllib.request.Request(url, headers={'Authorization': f'Bearer {key}'}), timeout=10) as reply:
                return sum(gpu['num_running_reqs'] + gpu['num_waiting_reqs'] for gpu in json.load(reply)['loads'])
        except (OSError, ValueError, KeyError, TypeError):
            return None

    def request(self, prompt, effort, tokens):
        body = {'model': self.args.model, 'stream': True, 'max_tokens': tokens,
                'messages': [{'role': 'user', 'content': prompt}]}
        if effort:
            body['reasoning_effort'] = effort
        # The local server gets a new key whenever it starts, so read the file each time.
        key = self.args.api_key_file.read_text().strip()
        request = urllib.request.Request(self.args.base_url.rstrip('/') + '/chat/completions', json.dumps(body).encode(),
                                         {'Authorization': f'Bearer {key}', 'Content-Type': 'application/json'})
        text, finish = [], None
        with self.open(request, timeout=3600) as stream:
            for line in stream:
                data = line.decode(errors='replace').strip().removeprefix('data:').strip()
                if not data.startswith('{'):
                    continue
                for choice in json.loads(data).get('choices', []):
                    text.append(choice.get('delta', {}).get('content') or '')
                    finish = choice.get('finish_reason') or finish
        if finish is None:
            raise ConnectionError('the stream ended early')
        return ''.join(text) if finish == 'stop' else ''

    def reply(self, path, prompt, effort, tokens):
        """The saved reply, or a new one. Empty if the model ran out of tokens or the request is refused."""
        wait = self.args.retry_seconds
        while not path.exists():
            try:
                save(path, self.request(prompt, effort, tokens))
            except urllib.error.HTTPError as error:
                if error.code in (400, 413, 422):
                    say(path, f'refused with HTTP {error.code}')
                    save(path, '')
                else:
                    time.sleep(wait)
            except (OSError, ValueError):
                time.sleep(wait)  # a server that restarts needs minutes, and the caller holds the deadline
        return path.read_text()


class Slots:
    """Room for --jobs samples. The proof search is busiest in its first hours and later leaves much of a local server
    idle. More samples start then, at most one a minute, because each needs a moment to show up in the load."""

    def __init__(self, args, model):
        self.free, self.model = args.jobs, model
        self.change, self.next_look = threading.Condition(), time.monotonic() + args.extra_after

    def room(self):
        if not self.model.local or time.monotonic() < self.next_look:
            return False
        load = self.model.load()
        room = load is not None and load < ROOM
        self.next_look = time.monotonic() + (60 if room else 30)
        return room

    @contextmanager
    def one(self):
        with self.change:
            while not (steady := self.free > 0) and not self.room():
                self.change.wait(10)
            self.free -= steady
        try:
            yield
        finally:
            with self.change:
                self.free += steady
                self.change.notify()


def define(args, model, name, _):
    prompt = fill((PROMPTS / 'definitions.md').read_text(), question=(args.questions / name).read_text().strip())
    reply = args.out / 'replies' / name
    text = model.reply(reply, prompt, args.effort, args.max_output_tokens).strip()
    if text:
        save(args.out / f'{Path(name).stem}.md', text + '\n')
    say(name, f'{len(text)} characters of definitions')


def article(reply):
    start, end = reply.find('\\documentclass'), reply.rfind('\\end{document}')
    return reply[start:end] + '\\end{document}\n' if 0 <= start < end else ''


def problem(tex):
    """What is wrong with the document, or an empty string. The text comes from a model, so it compiles in a sandbox."""
    with tempfile.TemporaryDirectory() as temp:
        source = Path(temp, 'main.tex')
        source.write_text(tex)
        command = ['prlimit', '--cpu=20', '--as=1610612736', '--fsize=33554432', '--', 'bwrap', '--new-session',
                   '--unshare-all', '--die-with-parent', '--clearenv', '--setenv', 'HOME', '/home/check',
                   '--setenv', 'PATH', '/usr/bin', '--setenv', 'LC_ALL', 'C', '--symlink', 'usr/lib', '/lib']
        for path in SHARED:
            command += ['--ro-bind-try', path, path]
        cache = Path(os.environ.get('XDG_CACHE_HOME') or Path.home() / '.cache', 'tectonic').resolve()
        command += ['--dev', '/dev', '--ro-bind', str(cache), '/home/check/.cache/tectonic',
                    '--ro-bind', str(Path(shutil.which('tectonic')).resolve()), '/tectonic',
                    '--ro-bind', str(source), '/in/main.tex', '--size', '100663296', '--tmpfs', '/tmp',
                    '--chdir', '/tmp', '--', '/usr/bin/sh', '-ec', BUILD]
        try:
            done = subprocess.run(command, stdin=subprocess.DEVNULL, capture_output=True, timeout=35)
        except subprocess.TimeoutExpired:
            return 'The document took too long to compile.'
    log = done.stderr.decode(errors='replace')
    if done.returncode:
        return log[-4000:] or 'The document does not compile.'
    pages = re.findall(r'^Pages:\s*(\d+)', log.rpartition('=== PDF ===')[2], re.M)
    if len(pages) != 1 or not 1 <= int(pages[0]) <= 20:
        return f'Expected 1 to 20 pages, got {" ".join(pages) or "none"}.'
    return '\n'.join(line for line in log.splitlines() if any(w in line.lower() for w in WARNINGS))[:4000]


def says(reply, label, word):
    verdict = re.search(rf'^\W*{label}:\W*(\w+)', reply, re.I | re.M)
    return bool(verdict) and verdict[1].lower() == word


def with_notes(args, name, question):
    """The question, and its definition notes if there are any."""
    notes = args.notes / f'{Path(name).stem}.md' if args.notes else None
    if not notes or not notes.exists():
        return question.strip()
    return f'{question.strip()}\n\n% Definition notes. They are not part of the question.\n\n{notes.read_text().strip()}'


def answer(args, model, name, number):
    accepted = args.out / 'accepted' / name
    if accepted.exists():
        return
    question = with_notes(args, name, (args.questions / name).read_text())
    work = args.out / 'samples' / name / f'{number:02d}'
    tex = article(model.reply(work / 'reply.md', fill((PROMPTS / 'oneshot.md').read_text(), question=question,
                                                      preamble=PREAMBLE), args.effort, args.max_output_tokens))
    if not tex:
        return say(name, number, 'no article')
    # TeX stops at the first error, so a document with several needs a repair for each.
    for attempt in range(REPAIRS + 1):
        log = problem(tex) if tex else 'The reply holds no document.'
        if not log:
            break
        save(work / f'compile-{attempt}.log', log)
        if not tex or attempt == REPAIRS:
            return say(name, number, 'does not compile')
        tex = article(model.reply(work / f'repair-{attempt}.md', fill(REPAIR, preamble=PREAMBLE, log=log, article=tex),
                                  args.referee_effort, args.max_output_tokens))
    save(work / 'main.tex', tex)
    prompt = fill((PROMPTS / 'referee.md').read_text(), question=question, article=tex.strip())
    for vote in range(args.votes):
        if accepted.exists():
            return
        reply = model.reply(work / f'vote-{vote}.md', prompt, args.referee_effort, args.max_output_tokens)
        if not says(reply, 'VERDICT', 'accept'):
            return say(name, number, f'turned down by referee {vote + 1}')
    parts = {'question': question, 'article': tex.strip()}
    for critic in range(CRITICS):
        claim = model.reply(work / f'critic-{critic}.md', fill((PROMPTS / 'critic.md').read_text(), **parts),
                            args.effort, args.max_output_tokens)
        if not says(claim, 'ERROR', 'found'):
            continue
        prompt = fill((PROMPTS / 'claim.md').read_text(), claim=claim.strip(), **parts)
        fatal = [says(model.reply(work / f'check-{critic}-{checker}.md', prompt, args.effort, args.max_output_tokens),
                      'CLAIM', 'fatal') for checker in range(CHECKERS)]
        if sum(fatal) * 2 > CHECKERS:
            return say(name, number, f'turned down by critic {critic + 1}')
    if not accepted.exists():
        save(accepted, tex)
        say(name, number, 'accepted')


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('action', choices=['define', 'answer'])
    for flag in ['--questions', '--out', '--api-key-file']:
        parser.add_argument(flag, type=Path, required=True)
    parser.add_argument('--notes', type=Path)
    parser.add_argument('--base-url', required=True)
    parser.add_argument('--model', required=True)
    parser.add_argument('--samples', type=int, default=8)
    parser.add_argument('--votes', type=int, default=8)
    parser.add_argument('--jobs', type=int, default=8)
    parser.add_argument('--effort', default='max')
    parser.add_argument('--referee-effort', default='low')
    parser.add_argument('--max-output-tokens', type=int, default=262144)
    parser.add_argument('--retry-seconds', type=float, default=30)
    parser.add_argument('--extra-after', type=float, default=7200)
    args = parser.parse_args()
    args.votes = max(args.votes, 1)
    action, samples = (define, 1) if args.action == 'define' else (answer, args.samples)
    names = sorted(path.name for path in args.questions.glob('*.tex'))
    model = Model(args)
    slots = Slots(args, model)

    def sample(name, number):
        with slots.one():
            action(args, model, name, number)

    # One sample of every question comes before the second of any.
    with ThreadPoolExecutor(args.jobs + EXTRA) as pool:
        runs = [pool.submit(sample, name, number) for number in range(samples) for name in names]
        for run in runs:
            if run.exception():
                say('failed:', repr(run.exception()))
    if action is answer:
        say(len(list((args.out / 'accepted').glob('*.tex'))), 'of', len(names), 'questions have an accepted article')


if __name__ == '__main__':
    main()
