#!/usr/bin/env python3
"""Ask the model for whole texts, next to the swarm. firstproof-run.sh calls this for DEFINITIONS=N and ONESHOT=N.

    firstproof-ask.py define --questions DIR --out DIR --base-url URL --api-key-file FILE --model ID --samples N
    firstproof-ask.py papers --questions DIR --out DIR --base-url URL --api-key-file FILE --model ID
    firstproof-ask.py answer --questions DIR --out DIR --base-url URL --api-key-file FILE --model ID --samples N
    firstproof-ask.py lean --questions DIR --out DIR --base-url URL --api-key-file FILE --model ID --samples N --results FILE

"define" writes OUT/<question>.md, N independent notes with the exact definitions behind the terms in a question. Pass
OUT to the swarm as --references.

"papers" writes OUT/<question>.md, theorems and definitions from arXiv papers that a proof may cite. The model chooses the
searches, the papers and the passages. A passage that is not word for word in the source of its paper is thrown away.
With --before YYYYMMDD it finds only what was on arXiv by that day. --arxiv-index names the output of arxiv-index.py.

"answer" is for questions the swarm cannot prove. Each sample is one reply that has to hold a whole article. It is
accepted only if it compiles offline, has at most 20 pages, leaves no step to a program, and eight separate referee
sessions in a row accept it. One vote against it is enough. With --papers DIR the results that it cites are then looked
up on arXiv, and a published statement that contradicts the cited one turns it down. Three readers of each paper that
it quotes check whether the paper proves the result in the case where the article uses it, and one of them can turn it
down. Then three referees read it at full effort, and one of them can turn it down. Three more ignore the proofs
and compare the result with what the question asks for, and two of them can turn it down. Another three look only for a
known theorem in a stronger form than it has, and one of them is enough. Then two critics are told
that it contains a fatal error and look for it. They see neither notes nor papers, because readers trust a quote even
where the paper words a definition loosely. Three checkers judge what a critic reports, and two of them are enough to
turn the article down. Then three readers have to write out the proof of the hardest step, and others get one lemma
each and see nothing else. The article is turned down if two cannot prove the hardest step, or two cannot prove the
same lemma. With --second-model ID that model, at the same endpoint, reads the article last, five times, and two votes
against it are enough. A model often believes its own false step, and another one may not. Its author gets no second
try with that article. If the second model does not reply for an hour, the article counts without it. Once three
articles have failed these last two checks, the question gets no answer in plain language. After an article is
accepted, its author gets the objections of single readers and goes over it once more. A better version takes its place
if it passes all of these checks. With --revisions N the author gets the report on a rejected article and writes a
better article, up to N times, and each version goes through all of these checks. With --rounds N the work on a
question goes on after all of its samples have failed: two teams write notes on what the failed articles establish and
what is missing, eight new articles per team start from the notes, and the next notes from those articles. No referee
sees these notes. Lean checks none of this. OUT/accepted gets the first accepted article of each question, which also
ends the work on it. With --notes DIR and --papers DIR the author and the readers also get the definitions and the
published results. The referees at full effort wait for the search for papers to end, at most --papers-wait seconds
after the start, because a paper can show that a note is wrong. At most --jobs samples run at once. After two hours a
local server that has fewer than 64 requests gets more of them.

"lean" watches FILE, the results.json of the swarm, until it is stopped. Lean can prove a statement that leaves out a
condition, and then the proof is worthless. For each article with a Lean proof, N readers at full effort compare the
theorem with the question, the notes and the published results. OUT gets <sha256 of the article>.gap with a report if
most of them find a gap, otherwise <sha256 of the article>.ok. The article can be thinner than the proof. So N more
readers see only the question and the article, and <sha256 of the article>.thin says what most of them miss in it.

Repeat the command to resume. It keeps every finished reply and vote.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request

sys.path.insert(0, str(Path(__file__).resolve().parent))  # python3 -I leaves it out
import firstproof_papers  # noqa: E402

PROMPTS = Path(__file__).resolve().parents[1] / 'examples/firstproof'
BLANK = (PROMPTS / 'blank.tex').read_text()
PREAMBLE = BLANK[:BLANK.index('No solution claimed.')].strip()
REPAIRS = 5
STRICT, CRITICS, CHECKERS = 3, 2, 3
ASKED, KNOWN, LEMMAS, ALONE, STEPS = 3, 3, 8, 2, 3
SECOND, AGAINST, DOUBTS, PATIENCE = 5, 2, 3, 3600
SECOND_EFFORT = 'high'
PROVERS, LAST = 'readers who had to prove a step', 'the second model'
BETTER, SHOWN_OBJECTIONS = 2, 5
# Asked for more detail, authors have put a false reason into a right article.
NO_OBJECTION = '''No reader objects, so leave out steps 2 and 3. Read the article once more and correct only what is plainly \
wrong on the page: a misprint, a symbol or formula that contradicts the lines around it, a garbled sentence, a leftover of \
a draft. Do not add an argument, a reason or a detail. Repeat everything else word for word.'''
CODE = r'\\begin\{(verbatim|lstlisting|minted)|\b(Sage(Math)?|Magma|Macaulay ?2|SymPy|Mathematica) (code|script|program|computation)'
RUN_BY_NOBODY = '''The article leaves a step to a program. Nobody has run it, and no reader can, so the step is unproved. Do the \
calculation in the article, with every intermediate result that a reader needs to follow it by hand, or find a proof that \
needs no such calculation.'''
TEAMS, AUTHORS, SHOWN, LATE = 2, 8, 6, 2  # the next round does not wait for the last LATE articles
TEAM_NOTES = '''% Notes of the group that works on this question. They are not part of the question. All earlier attempts failed. \
What the notes call established was checked by one reader. Check it again, and prove in the article whatever you use.
% Nobody needs another article that repeats the notes and leaves the gap open. Work on the gap. Try the ways forward, and \
your own ideas, until one of them closes it. Only if all of them fail, prove something new that brings the answer closer, \
such as a harder special case, a sharper reduction or a counterexample to a natural approach, and say plainly what is \
still missing.'''
ROOM, EXTRA = 64, 40
ROUNDS, SEARCHES, RESULTS, PICKS, QUOTES, ROOM_FOR_QUOTES = 2, 8, 8, 6, 8, 60_000
CITED, SOURCES = 5, 4
SILENT = 3  # empty replies in a row that are taken for an answer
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
/usr/bin/cat > main.tex
"$TECTONIC" --untrusted --only-cached --keep-logs -o . main.tex >&2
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

    def request(self, prompt, effort, tokens, step):
        body = {'model': self.args.model, 'stream': True, 'max_tokens': tokens,
                'messages': [{'role': 'user', 'content': prompt}]}
        if effort:
            body['reasoning_effort'] = effort
        # The local server gets a new key whenever it starts, so read the file each time.
        key = self.args.api_key_file.read_text().strip()
        request = urllib.request.Request(self.args.base_url.rstrip('/') + '/chat/completions', json.dumps(body).encode(),
                                         {'Authorization': f'Bearer {key}', 'Content-Type': 'application/json',
                                          **({'X-Step': step} if self.local else {})})
        text, finish = [], None
        with self.open(request, timeout=3600) as stream:
            for line in stream:
                data = line.decode(errors='replace').strip().removeprefix('data:').strip()
                if not data.startswith('{'):
                    continue
                for choice in json.loads(data).get('choices', []):
                    text.append(choice.get('delta', {}).get('content') or '')
                    finish = choice.get('finish_reason') or finish
        # An error in the middle of a stream has the finish reason "error". Saved as an empty reply, it would count as a
        # rejection or a failed article.
        if finish in (None, 'error'):
            raise ConnectionError('the stream ended early')
        return ''.join(text) if finish == 'stop' else None

    def reply(self, path, prompt, effort, tokens, patience=float('inf')):
        """The saved reply, or a new one. Empty if the model ran out of tokens, stopped three times without a word, or the
        request is refused. Also empty, but not saved, if the calls fail for PATIENCE seconds."""
        wait, silent, end = self.args.retry_seconds, 0, None
        while not path.exists():
            try:
                step = path.with_suffix('').relative_to(self.args.out).as_posix()
                text = self.request(prompt, effort, tokens, step)
                silent += text is not None and not text.strip()
                if text is None or text.strip() or silent == SILENT:
                    save(path, (text or '').strip() and text)
            except urllib.error.HTTPError as error:
                if error.code in (400, 413, 422):
                    say(path, f'refused with HTTP {error.code}')
                    save(path, '')
                else:
                    time.sleep(wait)
            except (OSError, ValueError):
                time.sleep(wait)  # a server that restarts needs minutes, and the caller holds the deadline
            end = end or time.monotonic() + patience
            if not path.exists() and time.monotonic() > end:
                say(path, 'no reply')
                return ''
        return path.read_text()


class Harness(Model):
    """The competition controller owns the key, request slots, TeX sandbox and output files.

    One private pipe per question and role. Each call is a single JSON line in each
    direction. Readers share the pipe, never their conversations.
    """
    local = False

    def __init__(self, args, primary=None):
        self.args, self.final_reader = args, primary is not None
        if primary is None:
            self.lock = threading.Lock()
            self.output, sys.stdout = sys.stdout, sys.stderr
        else:
            self.lock, self.output = primary.lock, primary.output

    def exchange(self, **message):
        with self.lock:
            print(json.dumps(message, ensure_ascii=False), file=self.output, flush=True)
            line = sys.stdin.readline()
            if not line:
                raise RuntimeError('competition controller closed the pipe')
            return json.loads(line)

    def request(self, prompt, effort, tokens, step):
        return self.exchange(step=step, prompt=prompt, final_reader=self.final_reader)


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
    """Join --samples notes. One note alone can leave out a condition or deny it, and every reader then trusts it."""
    prompt = fill((PROMPTS / 'definitions.md').read_text(), question=(args.questions / name).read_text().strip())
    notes = {}

    def ask(number):
        reply = args.out / 'replies' / name / f'{number}.md'
        return number, model.reply(reply, prompt, args.effort, args.max_output_tokens).strip()

    with ThreadPoolExecutor(args.samples) as pool:
        for run in as_completed([pool.submit(ask, number) for number in range(args.samples)]):
            number, text = run.result()
            if not text:
                continue
            notes[number] = text
            parts = [notes[number] for number in sorted(notes)]
            if len(parts) > 1:
                parts = [f'# Note {k} of {len(parts)}, written independently of the others\n\n{part}' for k, part in enumerate(parts, 1)]
            # The caller does not wait forever, so save what is there.
            save(args.out / f'{Path(name).stem}.md', '\n\n'.join(parts) + '\n')
    say(name, f'{len(notes)} definition notes, {sum(map(len, notes.values()))} characters')


def unversioned(number):
    return re.sub(r'v\d+$', '', number)


def papers(args, model, name, _):
    """Copy passages from the papers that the question names, then search, pick papers and copy passages. The second round
    knows what the first one found."""
    question = with_notes(args, name, (args.questions / name).read_text())
    work = args.out / 'replies' / Path(name).stem

    def quoted(papers):
        with ThreadPoolExecutor(PICKS) as pool:
            return [*filter(None, pool.map(lambda p: passages(args, model, work, p, 'quote.md', question=question), papers))]

    listed, asked = {unversioned(paper['id']): paper for paper in args.arxiv.named(question)}, []
    sections = quoted(listed.values())
    for turn in range(ROUNDS):
        earlier = '\n'.join(['These papers have already been read:', *(title for title, _ in sections), '',
                             'These searches have already been made:', *asked, '',
                             'Search for what is still missing.']) if listed or asked else ''
        reply = model.reply(work / f'search-{turn}.md', fill((PROMPTS / 'search.md').read_text(), question=question,
                                                            count=str(SEARCHES), found=earlier),
                            args.referee_effort, args.max_output_tokens)
        queries = [line for line in reply.splitlines() if line.strip()][:SEARCHES]
        found = [paper for query in queries for paper in args.arxiv.search(query, RESULTS)]
        fresh = {number: paper for paper in found if (number := unversioned(paper['id'])) not in listed}
        asked, listed = asked + queries, listed | fresh
        if not fresh:
            continue
        sections += quoted(pick(args, model, work / f'pick-{turn}.md', fresh, PICKS, question))
    text, count = '', 0
    for title, body in sections:
        if len(text) + len(body) <= ROOM_FOR_QUOTES:
            text, count = f'{text}## {title}\n\n{body}\n\n', count + 1
    if text:
        save(args.out / f'{Path(name).stem}.md', text)
    save(args.out / 'searched' / Path(name).stem, '')
    say(name, f'{len(asked)} searches, {len(listed)} papers listed, passages from {count}')


def pick(args, model, path, papers, count, question):
    """The papers that the model wants to read. The keys of PAPERS are arXiv numbers without a version."""
    shown = '\n\n'.join(f"{p['id']} ({p['date']}) {p['title']}\n{p['authors'][:200]}\n{p['abstract'][:1500]}"
                        for p in papers.values())
    reply = model.reply(path, fill((PROMPTS / 'pick.md').read_text(), question=question, count=str(count), papers=shown),
                        args.referee_effort, args.max_output_tokens)
    numbers = dict.fromkeys(map(unversioned, re.findall(r'[\w.\-/]+', reply)))
    return [papers[number] for number in numbers if number in papers][:count]


def passages(args, model, work, paper, template, **parts):
    """What the model copies from one paper, or None."""
    source = args.arxiv.source(paper['id'])
    if not source:
        return None
    reply = model.reply(work / f"{paper['id'].replace('/', '-')}.md",
                        fill((PROMPTS / template).read_text(), paper=source, count=str(QUOTES), **parts),
                        args.referee_effort, args.max_output_tokens)
    solid = firstproof_papers.squeeze(source)
    quotes = [(name, text.strip()) for name, text in re.findall(r'<quote name="([^"\n]*)">(.*?)</quote>', reply, re.S)
              if text.strip() and firstproof_papers.squeeze(text) in solid]
    if not quotes:
        return None
    body = '\n\n'.join(f'{name}:\n{text}' for name, text in quotes)
    macros = firstproof_papers.macros(body, source)
    if macros:
        body += '\n\nThe commands of this paper:\n' + '\n'.join(macros)
    return f"arXiv:{paper['id']}, {paper['authors']}, {paper['title']} ({paper['date'][:4]})", body


def article(reply):
    start, end = reply.find('\\documentclass'), reply.rfind('\\end{document}')
    return reply[start:end] + '\\end{document}\n' if 0 <= start < end else ''


def problem(tex):
    """What is wrong with the document, or an empty string. The text comes from a model, so it compiles in a sandbox."""
    cache = str(Path(os.environ.get('XDG_CACHE_HOME') or Path.home() / '.cache', 'tectonic').resolve())
    tectonic = str(Path(shutil.which('tectonic')).resolve())
    command = ['prlimit', '--cpu=20', '--as=1610612736', '--fsize=33554432', '--', 'bwrap', '--new-session',
               '--unshare-all', '--die-with-parent', '--clearenv', '--setenv', 'HOME', '/tmp/home',
               '--setenv', 'PATH', '/usr/bin', '--setenv', 'LC_ALL', 'C', '--setenv', 'TECTONIC', tectonic,
               '--setenv', 'XDG_CACHE_HOME', str(Path(cache).parent), '--symlink', 'usr/lib', '/lib']
    for path in SHARED:
        command += ['--ro-bind-try', path, path]
    command += ['--dev', '/dev', '--size', '100663296', '--tmpfs', '/tmp', '--ro-bind', cache, cache,
                '--ro-bind', tectonic, tectonic, '--chdir', '/tmp', '--', '/usr/bin/sh', '-ec', BUILD]
    try:
        done = subprocess.run(command, input=tex.encode(), capture_output=True, timeout=35)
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
    """The question with its definition notes and published results, if there are any."""
    parts = [question.strip()]
    for folder, title in ((args.notes, 'Definition notes. They are not part of the question.'),
                          (args.papers, 'Published results, copied word for word from the papers. They are not part of '
                                        'the question.')):
        path = folder / f'{Path(name).stem}.md' if folder else None
        if path and path.exists():
            parts.append(f'% {title}\n\n{path.read_text().strip()}')
    return '\n\n'.join(parts)


def wait_for_papers(args, name):
    """Wait until the search for papers is over, or until --papers-wait seconds after the start. Its process can fail."""
    while args.papers and not (args.papers / 'searched' / Path(name).stem).exists() and time.monotonic() < args.papers_end:
        time.sleep(min(args.retry_seconds, 10))


def compiled(args, model, work, reply):
    """The article in a reply, once it compiles, or an empty string and the reason."""
    tex = article(reply)
    if not tex:
        return '', 'no article'
    # TeX stops at the first error, so a document with several needs a repair for each.
    for attempt in range(REPAIRS + 1):
        if tex and isinstance(model, Harness):
            result = model.exchange(compile=tex)
            log = result.get('error', '')
            if not log:
                # Every reader must see precisely the bytes that compiled.
                tex = result['tex']
        else:
            log = problem(tex) if tex else 'The reply holds no document.'
        if not log:
            save(work / 'main.tex', tex)
            return tex, ''
        save(work / f'compile-{attempt}.log', log)
        if not tex or attempt == REPAIRS:
            break
        tex = article(model.reply(work / f'repair-{attempt}.md', fill(REPAIR, preamble=PREAMBLE, log=log, article=tex),
                                  args.referee_effort, args.max_output_tokens))
    return '', 'does not compile'


def settled(args, name):
    """Whether the work on a question is over: an article is accepted, or DOUBTS of them passed the referees and the critics
    and failed one of the last two checks. With enough attempts an error that the model believes gets past every reader."""
    doubted = args.out / 'doubted' / name
    return (args.out / 'accepted' / name).exists() or doubted.exists() and len([*doubted.iterdir()]) >= DOUBTS


def objection(args, model, work, parts, name, question):
    """Who turned the article down and the report, or two empty strings. QUESTION has no notes and no papers."""
    prompt = fill((PROMPTS / 'referee.md').read_text(), **parts)
    for vote in range(args.votes):
        if settled(args, name):
            break
        reply = model.reply(work / f'vote-{vote}.md', prompt, args.referee_effort, args.max_output_tokens)
        if not says(reply, 'VERDICT', 'accept'):
            return f'referee {vote + 1}', reply
    if args.papers and not settled(args, name) and (report := misquoted(args, model, work, parts)):
        return 'its sources', report
    # A definition note can be wrong and mislead every reader. A paper can show it, so nothing is accepted before the
    # search ends.
    wait_for_papers(args, name)
    parts['question'] = with_notes(args, name, question)
    if args.papers and not settled(args, name) and (report := unproved(args, model, work, parts, question)):
        return 'a paper that it cites', report
    if settled(args, name):
        return '', ''

    def full(name, template, question, **more):
        prompt = fill((PROMPTS / template).read_text(), **{**parts, 'question': question, **more})
        return model.reply(work / f'{name}.md', prompt, args.effort, args.max_output_tokens)

    def attack(critic):
        """What a critic reports, if most checkers call it fatal."""
        claim = full(f'critic-{critic}', 'critic.md', question)
        if not says(claim, 'ERROR', 'found'):
            return ''
        with ThreadPoolExecutor(CHECKERS) as pool:
            checks = pool.map(lambda k: full(f'check-{critic}-{k}', 'claim.md', question, claim=claim.strip()), range(CHECKERS))
        return claim if sum(says(check, 'CLAIM', 'fatal') for check in checks) * 2 > CHECKERS else ''

    with ThreadPoolExecutor(STRICT) as pool:
        replies = [*pool.map(lambda k: full(f'strict-{k}', 'referee.md', parts['question']), range(STRICT))]
    against = [reply for reply in replies if not says(reply, 'VERDICT', 'accept')]
    # One against two was right more often than not. An empty reply is no objection.
    if any(reply.strip() for reply in against) or len(against) * 2 > STRICT:
        return 'a referee at full effort', max(against, key=len)
    if not settled(args, name):
        with ThreadPoolExecutor(ASKED) as pool:
            replies = [*pool.map(lambda k: full(f'asked-{k}', 'answered.md', parts['question']), range(ASKED))]
        against = [reply for reply in replies if says(reply, 'ANSWER', 'incomplete')]
        if len(against) * 2 > ASKED:
            return 'readers who compared it with the question', against[0]
    if not settled(args, name):
        with ThreadPoolExecutor(KNOWN) as pool:
            replies = [*pool.map(lambda k: full(f'known-{k}', 'known.md', parts['question']), range(KNOWN))]
        # Those who remember the theorem in the same wrong form do not object, so one is enough.
        against = [reply for reply in replies if says(reply, 'KNOWN', 'stronger')]
        if against:
            return 'a reader who checked the known theorems', against[0]
    if not settled(args, name):
        with ThreadPoolExecutor(CRITICS) as pool:
            for number, claim in enumerate(pool.map(attack, range(CRITICS)), 1):
                if claim:
                    return f'critic {number}', claim
    if not settled(args, name) and (report := unprovable(args, model, work, parts)):
        return PROVERS, report
    if args.second and not settled(args, name):
        prompt = fill((PROMPTS / 'referee.md').read_text(), **parts)
        with ThreadPoolExecutor(SECOND) as pool:
            replies = [*pool.map(lambda k: args.second.reply(work / f'second-{k}.md', prompt, SECOND_EFFORT,
                                                             args.max_output_tokens, PATIENCE), range(SECOND))]
        if isinstance(model, Harness) and any(not reply.strip() for reply in replies):
            raise ValueError('incomplete final review')
        against = [reply for reply in replies if reply.strip() and not says(reply, 'VERDICT', 'accept')]
        if len(against) >= AGAINST:
            return LAST, '\n\n'.join(against[:2])
    return '', ''


def unprovable(args, model, work, parts):
    """The report on a step that readers cannot prove, or an empty string. In a convincing article every reader trusts the
    lemma that hides the difficulty. So some readers write out the proof of the hardest step themselves, and others see
    one lemma and nothing else."""
    def fails(name, template, word, **more):
        reply = model.reply(work / f'{name}.md', fill((PROMPTS / template).read_text(), **more), args.effort, args.max_output_tokens)
        return reply if says(reply, word, 'gap') or says(reply, word, 'false') else ''

    def lemma(numbered):
        number, (name, body) = numbered
        for reading in range(ALONE):
            report = fails(f'lemma-{number}-{reading}', 'lemma.md', 'LEMMA', lemma=body.strip())
            if not report:
                return ''
        return f'Readers who saw only this part of the article could not prove it: {name}\n\n{report}'

    def lemmas():
        reply = model.reply(work / 'split.md', fill((PROMPTS / 'split.md').read_text(), **parts), args.referee_effort,
                            args.max_output_tokens)
        found = re.findall(r'<lemma name="([^"\n]*)">(.*?)</lemma>', reply, re.S)[:LEMMAS]
        with ThreadPoolExecutor(LEMMAS) as pool:
            return next(filter(None, pool.map(lemma, enumerate(found))), '')

    def steps():
        with ThreadPoolExecutor(STEPS) as pool:
            against = [*filter(None, pool.map(lambda k: fails(f'step-{k}', 'step.md', 'STEP', **parts), range(STEPS)))]
        return against[0] if len(against) * 2 > STEPS else ''

    with ThreadPoolExecutor(2) as pool:
        return next(filter(None, [run.result() for run in [pool.submit(lemmas), pool.submit(steps)]]), '')


def misquoted(args, model, work, parts):
    """The report on a cited result that published papers state differently, or an empty string. Papers that nobody
    finds prove nothing, so only a citation that they contradict counts."""
    reply = model.reply(work / 'cited.md', fill((PROMPTS / 'cited.md').read_text(), count=str(CITED), **parts),
                        args.referee_effort, args.max_output_tokens)

    def trace(numbered):
        number, (name, body) = numbered
        folder = work / f'cited-{number}'
        statement = re.search(r'<statement>(.*?)</statement>', body, re.S)
        if not statement:
            return ''
        cited = f'{name}\n{statement[1].strip()}'
        found = {unversioned(paper['id']): paper for query in re.findall(r'<search>(.*?)</search>', body, re.S)[:3]
                 for paper in args.arxiv.search(query, RESULTS)}
        if not found:
            return ''
        picked = pick(args, model, folder / 'pick.md', found, SOURCES,
                      f'What exactly does this known result say, and is this version of it right?\n\n{cited}')
        with ThreadPoolExecutor(SOURCES) as pool:
            sections = [*filter(None, pool.map(lambda p: passages(args, model, folder, p, 'trace.md', cited=cited), picked))]
        if not sections:
            return ''
        prompt = fill((PROMPTS / 'compare.md').read_text(), cited=cited,
                      passages='\n\n'.join(f'## {title}\n\n{body}' for title, body in sections))
        with ThreadPoolExecutor(CHECKERS) as pool:
            votes = pool.map(lambda k: model.reply(folder / f'compare-{k}.md', prompt, args.effort, args.max_output_tokens),
                             range(CHECKERS))
        wrong = [vote for vote in votes if says(vote, 'CITATION', 'wrong')]
        return f'The article misquotes a published result.\n\n{cited}\n\n{wrong[0].strip()}' if len(wrong) * 2 > CHECKERS else ''

    results = re.findall(r'<result name="([^"\n]*)">(.*?)</result>', reply, re.S)[:CITED]
    with ThreadPoolExecutor(CITED) as pool:
        return next(filter(None, pool.map(trace, enumerate(results))), '')


def unproved(args, model, work, parts, question):
    """The report on a quoted result that the article applies in a case that its paper does not prove, or an empty string.
    Every other reader sees only the quote, and a published statement can say more than its proof shows."""
    def read(number):
        source = args.arxiv.source(number)
        if not source:
            return ''
        prompt = fill((PROMPTS / 'proof.md').read_text(), question=question, article=parts['article'], paper=source)
        folder = work / f"proof-{number.replace('/', '-')}"
        with ThreadPoolExecutor(CHECKERS) as pool:
            votes = pool.map(lambda k: model.reply(folder / f'{k}.md', prompt, args.effort, args.max_output_tokens), range(CHECKERS))
        against = [vote for vote in votes if says(vote, 'USE', 'beyond')]
        # Who finds the restriction names it. The others overlooked it.
        return against[0] if against else ''

    quoted = re.findall(r'^## arXiv:(\S+),', parts['question'], re.M)
    with ThreadPoolExecutor(ROUNDS * PICKS) as pool:
        return next(filter(None, pool.map(read, [n for n in quoted if unversioned(n) in parts['article']])), '')


def version(args, model, name, label, work, template='oneshot.md', extra='', **parts):
    """One article and all of its checks: the article, the report that turned it down and its reader, or None if there is
    no article or the work on the question is over."""
    if settled(args, name):
        return None
    # The search for papers may have finished since the last version.
    question = (args.questions / name).read_text()
    prompt = fill((PROMPTS / template).read_text(), question=with_notes(args, name, question) + extra, preamble=PREAMBLE, **parts)
    tex, reason = compiled(args, model, work, model.reply(work / 'reply.md', prompt, args.effort, args.max_output_tokens))
    if not tex:
        return say(name, label, reason)
    shown = {'article': tex.strip(), 'question': with_notes(args, name, question)}
    reader, report = (('the ban on programs', RUN_BY_NOBODY) if re.search(CODE, tex) else
                      objection(args, model, work, shown, name, question.strip()))
    if settled(args, name):
        return None
    if not reader:
        if isinstance(model, Harness):
            pages = model.exchange(accept=hashlib.sha256(tex.encode()).hexdigest())
            if pages > 20:
                return tex, f'The article has {pages} pages. Shorten it to 20 without dropping any argument or credit.', 'length'
        save(args.out / 'accepted' / name, tex)
        say(name, label, 'accepted')
        return None if template == 'improve.md' else better(args, model, name, label, work, tex)
    say(name, label, f'turned down by {reader}')
    if reader in (PROVERS, LAST):
        save(args.out / 'doubted' / name / work.relative_to(args.out).as_posix().replace('/', ' '), report)
        if settled(args, name):
            return say(name, 'gets no answer in plain language, because the last checks have turned down', DOUBTS)
    return tex.strip(), report.strip() or 'No report.', reader


def objections(work):
    """What single readers hold against an article that was accepted all the same."""
    marks = {'second': ('VERDICT', 'partial', 'reject'), 'asked': ('ANSWER', 'incomplete'), 'step': ('STEP', 'gap', 'false'),
             'lemma': ('LEMMA', 'gap', 'false'), 'critic': ('ERROR', 'found')}
    found = []
    for path in sorted(work.glob('*.md')):
        kind, _, number = path.stem.partition('-')
        label, *words = marks.get(kind, ('',))
        reply = path.read_text()
        # A critic is told to find an error and may invent one.
        invented = kind == 'critic' and any(says(check.read_text(), 'CLAIM', 'mistaken') for check in work.glob(f'check-{number}-*.md'))
        if any(says(reply, label, word) for word in words) and not invented:
            found.append(reply.strip())
    return found


def better(args, model, name, label, work, tex):
    """Let the author go over an accepted article once more, with the objections of single readers. One vote is often wrong,
    but a grader may see the same gap. Without objections the author corrects only slips. The new version takes the place
    of the old one only if it passes every check."""
    for number in range(1, BETTER + 1):
        found = objections(work)
        if number > 1 and not found:
            break
        # The question counts as settled in args.out, so the new version gets a folder of its own.
        trial = argparse.Namespace(**{**vars(args), 'out': work / f'better-{number}'})
        report = '\n\n'.join(f'Reader {k}:\n{text}' for k, text in enumerate(found[:SHOWN_OBJECTIONS], 1)) or NO_OBJECTION
        work = trial.out / 'article'
        version(trial, model, name, f'{label} better version {number}', work, 'improve.md', article=tex, report=report)
        if not (trial.out / 'accepted' / name).exists():
            break
        tex = (trial.out / 'accepted' / name).read_text()
        save(args.out / 'accepted' / name, tex)


def answer(args, model, name, number):
    """One sample with its revisions. Returns the last version and its report if they all failed."""
    sample = args.out / 'samples' / name / f'{number:02d}'
    return revised(args, model, name, number, sample, version(args, model, name, number, sample))


def revised(args, model, name, label, work, draft):
    """Let the author work on an article that was turned down. Returns the last version and its report if they all failed."""
    last = draft
    for revision in range(1, args.revisions + 1):
        # The author can talk the second model into the same error. A new article has a better chance.
        if not draft or draft[2] == LAST:
            break
        last, draft = draft, version(args, model, name, f'{label} revision {revision}', work / f'revision-{revision}',
                                     'revise.md', article=draft[0], report=draft[1])
    return draft or last


def rounds(args, model, name, slots, runs):
    """Go on when the samples of a question have failed. A sample starts from nothing. Here two teams write down what the
    failed articles establish, what cannot work and what is missing. New articles start from these notes, and the next
    notes from those articles."""
    drafts = [run.result() for run in runs if not run.exception()]
    drafts = [draft for draft in drafts if draft]
    drafts = [(drafts[team::TEAMS] or drafts)[:SHOWN] for team in range(TEAMS)]
    notes, folder = [''] * TEAMS, args.out / 'rounds' / Path(name).stem

    def lead(number, team):
        attempts = [f'<attempt number="{k}">\n{article}\n</attempt>\n\n<report number="{k}">\n{report}\n</report>'
                    for k, (article, report, _) in enumerate(drafts[team], 1)]
        old = [f'<notes team="{k}">\n{text}\n</notes>' for k, text in enumerate(notes[team:] + notes[:team], 1) if text]
        prompt = fill((PROMPTS / 'team.md').read_text(), question=with_notes(args, name, (args.questions / name).read_text()),
                      notes='\n\n'.join(old) or 'This is the first round, so there are no notes yet.', attempts='\n\n'.join(attempts))
        with slots.one():
            return model.reply(folder / f'{number:02d}/team-{team}/notes.md', prompt, args.effort, args.max_output_tokens).strip()

    def author(number, team, k):
        label, work = f'round {number} team {team} article {k}', folder / f'{number:02d}/team-{team}/{k:02d}'
        with slots.one():
            draft = version(args, model, name, label, work, extra=f'\n\n{TEAM_NOTES}\n\n{notes[team]}')
            # The next round starts from the other reports. An article that failed only here is nearly done.
            return team, revised(args, model, name, label, work, draft) if draft and draft[2] == PROVERS else draft

    # The last articles of a round may still be on their way when the next round starts.
    with ThreadPoolExecutor(2 * TEAMS * AUTHORS) as pool:
        for number in range(1, args.rounds + 1):
            if not all(drafts) or settled(args, name):
                break
            notes = [new or old for new, old in zip([*pool.map(lead, [number] * TEAMS, range(TEAMS))], notes)]
            articles = [pool.submit(author, number, team, k) for k in range(AUTHORS) for team in range(TEAMS)]
            fresh = [[] for _ in range(TEAMS)]
            for count, run in enumerate(as_completed(articles), 1):
                if run.exception():
                    say('failed:', repr(run.exception()))
                elif run.result()[1]:
                    fresh[run.result()[0]].append(run.result()[1])
                if count >= len(articles) - LATE:
                    break
            drafts = [new or old for new, old in zip(fresh, drafts)]
            say(name, f'round {number} is over')


def lean(args, model):
    """Read each new theorem that has a proof and an article."""
    def check(name, result, digest):
        packet = json.loads((Path(result['proof_review']).parent / 'packet.json').read_text())
        # The readers get the notes and papers of today, and no proof, because Lean has checked that.
        theorem = {key: value for key, value in packet.items() if key not in ('question', 'background', 'proof')}
        wait_for_papers(args, name)
        prompt = fill((PROMPTS / 'lean.md').read_text(), theorem=json.dumps(theorem, ensure_ascii=False),
                      question=with_notes(args, name, (args.questions / name).read_text()))
        # A grader sees only the article, and Lean does not check that.
        text = next((path.read_text() for path in Path(result['writeup'].get('review', '')).parent.glob('build-*/main.tex')
                     if hashlib.sha256(path.read_bytes()).hexdigest() == digest), '')
        written = fill((PROMPTS / 'written.md').read_text(), article=text.strip(), question=(args.questions / name).read_text().strip())

        def ask(prefix, prompt):
            with ThreadPoolExecutor(args.samples) as pool:
                return [*pool.map(lambda k: model.reply(args.out / 'replies' / digest / f'{prefix}{k}.md', prompt, args.effort,
                                                        args.max_output_tokens), range(args.samples))]

        with ThreadPoolExecutor(2) as pool:
            readers = pool.submit(ask, 'written-', written) if text else None
            votes = ask('', prompt)
            missing = [vote for vote in readers.result() if says(vote, 'TEXT', 'missing')] if readers else []
        # This mark comes first, because the other one releases the article.
        if len(missing) * 2 > args.samples:
            save(args.out / f'{digest}.thin', missing[0])
        gaps = [vote for vote in votes if says(vote, 'VERDICT', 'gap')]
        if isinstance(model, Harness) and not any(says(vote, 'VERDICT', word)
                                                  for vote in votes for word in ('gap', 'faithful', 'inconclusive')):
            raise ValueError('no correspondence verdict')
        save(args.out / f"{digest}.{'gap' if len(gaps) * 2 > len(votes) else 'ok'}", (gaps or votes)[0])
        say(name, f'{len(gaps)} of {len(votes)} readers say that the Lean theorem does not answer the question,',
            f'{len(missing)} that the article leaves out a step')

    seen = {}
    with ThreadPoolExecutor(EXTRA) as pool:
        while True:
            try:
                results = json.loads(args.results.read_text())
            except (OSError, ValueError):
                results = {}
            for name, result in results.items():
                article = result.get('writeup') or {}
                digest = article.get('tex_sha256')
                if result['status'] == 'verified' and article.get('status') == 'draft' and digest not in seen:
                    seen[digest] = pool.submit(check, name, result, digest)
                    seen[digest].add_done_callback(lambda run: run.exception() and say('failed:', repr(run.exception())))
            if isinstance(model, Harness):
                # Rust hands us one completed proof and waits for its readers.
                for run in seen.values():
                    run.result()
                return
            time.sleep(5)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('action', choices=['define', 'papers', 'answer', 'lean'])
    for flag in ['--questions', '--out']:
        parser.add_argument(flag, type=Path, required=True)
    parser.add_argument('--harness', action='store_true', help='use the Rust controller on stdin/stdout')
    parser.add_argument('--api-key-file', type=Path)
    parser.add_argument('--notes', type=Path)
    parser.add_argument('--papers', type=Path)
    parser.add_argument('--papers-wait', type=float, default=7200)
    parser.add_argument('--results', type=Path)
    parser.add_argument('--before', default='')
    parser.add_argument('--arxiv-index', type=Path)
    parser.add_argument('--base-url')
    parser.add_argument('--model')
    parser.add_argument('--second-model', default='')
    parser.add_argument('--samples', type=int, default=8)
    parser.add_argument('--revisions', type=int, default=0)
    parser.add_argument('--rounds', type=int, default=0)
    parser.add_argument('--votes', type=int, default=8)
    parser.add_argument('--jobs', type=int, default=8)
    parser.add_argument('--effort', default='max')
    parser.add_argument('--referee-effort', default='low')
    parser.add_argument('--max-output-tokens', type=int, default=262144)
    parser.add_argument('--retry-seconds', type=float, default=30)
    parser.add_argument('--extra-after', type=float, default=7200)
    args = parser.parse_args()
    if args.harness:
        if args.api_key_file or args.base_url or args.model or args.second_model or args.rounds:
            parser.error('the competition controller owns the model and the single round')
        model = Harness(args)
    else:
        if not (args.api_key_file and args.base_url and args.model):
            parser.error('supply --api-key-file, --base-url and --model')
        model = Model(args)
    args.votes = max(args.votes, 1)
    args.papers_end = time.monotonic() + args.papers_wait
    if args.action == 'lean':
        return lean(args, model)
    action = {'define': define, 'papers': papers, 'answer': answer}[args.action]
    samples = args.samples if action is answer else 1
    # The searches for a question end after three hours. Looking up the citations of a finished article is worth it any time.
    args.arxiv = firstproof_papers.Arxiv(args.out / 'arxiv', args.before,
                                          3 * 3600 if action is papers else float('inf'), args.arxiv_index)
    names = sorted(path.name for path in args.questions.glob('*.tex'))
    if args.harness:
        args.second = Harness(args, model) if action is answer else None
    else:
        args.second = Model(argparse.Namespace(**{**vars(args), 'model': args.second_model})) if args.second_model else None
    slots = Slots(args, model)

    def sample(name, number):
        with slots.one():
            return action(args, model, name, number)

    # One sample of every question comes before the second of any.
    with ThreadPoolExecutor(args.jobs + EXTRA) as pool, ThreadPoolExecutor(len(names) or 1) as groups:
        runs = [(name, pool.submit(sample, name, number)) for number in range(samples) for name in names]
        if action is answer and args.rounds:
            runs += [(name, groups.submit(rounds, args, model, name, slots, [run for other, run in runs if other == name]))
                     for name in names]
        for _, run in runs:
            if args.harness:
                run.result()
            if run.exception():
                say('failed:', repr(run.exception()))
    if action is answer:
        say(len(list((args.out / 'accepted').glob('*.tex'))), 'of', len(names), 'questions have an accepted article')


if __name__ == '__main__':
    main()
