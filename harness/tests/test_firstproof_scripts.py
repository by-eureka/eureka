"""Exercise the First Proof scripts with stub programs. No model, Docker, GPU or network."""
import hashlib
import http.server
import io
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import unittest

ROOT = Path(__file__).resolve().parents[2]
RUN = ROOT / 'scripts/firstproof-run.sh'
ASK = ROOT / 'scripts/firstproof-ask.py'
PREPARE = ROOT / 'scripts/firstproof-prepare.sh'
BLANK = (ROOT / 'examples/firstproof/blank.tex').read_text()

# Virtual time: every sleep moves the clock at once, so a day of polling takes seconds.
CLOCK = r'''#!/bin/bash
case "$(basename "$0") $*" in
    'date +%s') cat "$CLOCK" ;;
    date*) exec /bin/date "$@" ;;
    sleep*) echo $(($(cat "$CLOCK") + $1)) > "$CLOCK.$$"; mv "$CLOCK.$$" "$CLOCK"; exec /bin/sleep 0.01 ;;
esac
'''
DOCKER = r'''#!/bin/bash
echo "docker $*" >> "$LOG"
case "$*" in
    'run --rm'*) for i in $(seq "${GPU_COUNT:-8}"); do echo "GPU $i: stub"; done ;;
    'run --detach'*) stat -c 'mode %a %n' "$WORK"/server "$WORK"/server/* >> "$LOG" ;;
    'inspect --format {{.RestartCount'*) [ -z "$CRASHES" ] || echo >> "$LOG.crashes"; cat "$LOG.crashes" 2>/dev/null | wc -l ;;
    'inspect --format {{range'*) echo "$STATE/packages " ;;
    'ps '*) echo leftover ;;
    logs*) echo "server_args $(cat "$WORK/server/key")" ;;
    save*) echo archive > "$3" ;;
    create*) echo container ;;
    cp*) mkdir -p "$3/mathlib" ;;
esac
'''
# The TeX sandbox: three pages, unless the document uses an unknown macro.
BWRAP = r'''#!/bin/bash
if [[ "$*" == *TECTONIC* ]] && grep -q 'unknown'; then echo '! Undefined control sequence' >&2; exit 1; fi
printf '\n=== PDF ===\nPages: 3\n' >&2
'''
HARNESS = f'''#!{sys.executable}
import hashlib, json, os, pathlib, signal, sys, time
clock = lambda: int(pathlib.Path(os.environ['CLOCK']).read_text())
log = open(os.environ['LOG'], 'a')
args = sys.argv[1:]
print('harness', json.dumps(args), file=log, flush=True)
get = lambda flag: args[args.index(flag) + 1]
if args[1] == 'index':
    pathlib.Path(get('--output')).touch()
    sys.exit()
mode = os.environ['MODE']
if mode == 'crash':
    sys.exit(101)
if mode == 'hang':
    signal.signal(signal.SIGTERM, lambda *_: (print('harness stopped', file=log, flush=True), sys.exit(1)))
    while True: time.sleep(0.05)
run = pathlib.Path(get('--run'))
run.mkdir(parents=True, exist_ok=True)
start = run / 'started.json'
if not start.exists():
    start.write_text(str(clock()))
if mode == 'late':
    while clock() < int(start.read_text()) + int(get('--seconds')): time.sleep(0.002)
if mode.startswith('answer'):
    article = 'An article.\\n'
    build = run / 'p001/translation-1/writeup/packet/build-a'
    build.mkdir(parents=True, exist_ok=True)
    (build / 'main.tex').write_text(article)
    digest = hashlib.sha256(article.encode()).hexdigest()
    paper = lambda status: {{'status': 'verified', 'writeup': {{'status': status, 'tex_sha256': digest}}}}
    (run / 'results.json').write_text(json.dumps({{'a.tex': paper('draft'), 'b c.tex': paper('abstained')}}))
if mode == 'answer, then die':
    os.kill(os.getpid(), signal.SIGKILL)
edition = pathlib.Path(get('--writeups'))
edition.mkdir(parents=True)
(edition / 'manifest.json').write_text('{{}}')
sys.exit(1)
'''


def program(path, text='#!/bin/sh\n'):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    path.chmod(0o755)


class Scripts(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.state, self.work = self.root / 'state', self.root / 'work'
        self.log, self.clock = self.root / 'log', self.root / 'clock'
        self.log.touch()
        self.clock.write_text('1000000')
        stubs = self.root / 'stubs'
        for name in ['pdfinfo', 'systemd-run', 'lake']:
            program(stubs / name)
        program(stubs / 'bwrap', BWRAP)
        program(stubs / 'python3', f'#!/bin/sh\nexec {sys.executable} "$@"\n')
        for name in ['date', 'sleep']:
            program(stubs / name, CLOCK)
        program(stubs / 'docker', DOCKER)
        program(stubs / 'setpriv', '#!/bin/sh\nshift 2\nexec "$@"\n')
        self.stubs = stubs
        self.env = {'PATH': f'{stubs}:/usr/bin:/bin', 'HOME': str(self.root), 'STATE': str(self.state),
                    'WORK': str(self.work), 'CLOCK': str(self.clock), 'LOG': str(self.log), 'JOBS': '2'}

    def script(self, *args, **env):
        return subprocess.run([str(a) for a in args], env=self.env | env, capture_output=True,
                              text=True, timeout=120)

    def serve(self):
        """Answer like SGLang: only the bearer key from the generated file is accepted."""
        test = self

        class Models(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                expected = 'Bearer ' + (test.work / 'server/key').read_text()
                test.keys.add(expected.removeprefix('Bearer '))
                good = self.path == '/v1/models' and self.headers['Authorization'] == expected
                self.send_response(200 if good else 401)
                self.end_headers()

            def log_message(self, *_):
                pass

        self.keys = set()
        server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Models)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        self.env['PORT'] = str(server.server_port)

    def calls(self, prefix):
        return [line for line in self.log.read_text().splitlines() if line.startswith(prefix)]


class Run(Scripts):
    def setUp(self):
        super().setUp()
        self.questions, self.answers = self.root / 'questions', self.root / 'answers'
        self.questions.mkdir()
        for name in ['a.tex', 'b c.tex']:
            (self.questions / name).write_text(f'Question {name}?\n')
        (self.questions / 'notes.txt').write_text('not a question')
        self.key = self.root / 'endpoint-key'
        self.key.write_text('sk-hosted-secret\n')
        self.key.chmod(0o600)
        self.endpoint = ['--base-url', 'https://models.example/v1', '--api-key-file', self.key, '--model', 'flash-x']

    def prepare(self, model=True):
        program(self.state / 'bin/tectonic')
        program(self.state / 'target/debug/harness', HARNESS)
        self.state.joinpath('manifest.json').write_text(json.dumps(
            {'model': {'path': 'models/flash', 'server': 'eureka-sglang:pinned'} if model else None}))

    def run_script(self, *options, **env):
        return self.script(RUN, *options, self.questions, self.answers, **env)

    def assert_answers(self, **expected):
        files = {p.name: p.read_text() for p in self.answers.iterdir()}
        self.assertEqual(files, {'a.tex': expected.get('a', BLANK), 'b c.tex': BLANK})

    def passes(self):
        return [json.loads(line.removeprefix('harness ')) for line in self.calls('harness [')]

    def test_without_the_prepare_step_every_question_still_has_an_abstention(self):
        result = self.run_script()
        self.assertEqual(result.returncode, 1)
        self.assertIn('run scripts/firstproof-prepare.sh first', result.stderr)
        self.assert_answers()
        self.prepare(model=False)
        result = self.run_script()
        self.assertEqual(result.returncode, 1)
        self.assertIn('without --hosted', result.stderr)
        self.assertEqual(self.calls('docker run --detach'), [])

    def test_the_local_key_is_private_and_the_server_stops(self):
        self.prepare()
        self.serve()
        result = self.run_script(MODE='answer')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assert_answers(a='An article.\n')
        self.assertIn('1 of 2 questions answered', result.stdout)
        self.assertEqual({args[args.index('--seeds') + 1] for args in self.passes()}, {'4'})
        self.assertEqual({line.split(' ', 2)[1]: Path(line.split(' ', 2)[2]).name for line in self.calls('mode 7')},
                         {'700': 'server'})
        self.assertEqual({line.split()[1] for line in self.calls('mode 6')}, {'600'})
        self.assertEqual(len(self.calls('mode 6')), 2)
        launch, = self.calls('docker run --detach')
        self.assertIn(f"--publish 127.0.0.1:{self.env['PORT']}:30000 ", launch)
        self.assertIn(f'--volume {self.state}/server-cache:/root/.cache ', launch)
        self.assertNotIn('--network', launch)
        self.assertIn('--engram-config {"placement":"cpu"} ', launch)
        self.assertIn('"thinking_mode":"thinking"}', launch)
        self.assertEqual(self.calls('docker')[-3:-2], ['docker ps -aq --filter label=harness.run'])
        self.assertIn('docker rm -f eureka-firstproof-sglang', self.log.read_text().split('run --detach')[1])
        # The key went to the server and to the harness by path alone.
        key, = self.keys
        self.assertEqual(len(key), 64)
        self.assertFalse((self.work / 'server/key').exists())
        self.assertEqual((self.work / 'server.log').read_text(), 'server_args [key]\n')
        texts = [result.stdout, result.stderr, self.log.read_text()]
        texts += [p.read_text() for p in self.work.rglob('*') if p.is_file()]
        self.assertFalse(any(key in text for text in texts))

    def test_one_deadline_covers_the_server_the_search_and_the_late_articles(self):
        self.prepare()
        plan = self.run_script('--dry-run')
        self.assertEqual(plan.returncode, 0, plan.stderr)
        self.assertIn('proof search for 82800 s, late articles for 2700 s, all stopped by 86400 s', plan.stdout)
        self.assertFalse(self.answers.exists() or self.work.exists())
        self.assertEqual(self.passes(), [])

        self.serve()
        self.env |= {'MODE': 'late', 'BUDGET_SECONDS': '7200'}
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)
        budgets = [int(args[args.index('--seconds') + 1]) for args in self.passes()]
        self.assertEqual(budgets[0], 3600)
        # The harness counts from its own first start, a little after the script's.
        started = int((self.work / 'run/started.json').read_text())
        self.assertEqual(started + budgets[1], 1000000 + 7200 - 900)
        self.assertLessEqual(int(self.clock.read_text()), 1000000 + 7200)
        # A rerun keeps the original clock.
        result = self.run_script()
        self.assertEqual((result.returncode, len(self.passes())), (0, 2))
        self.assert_answers()

    def test_a_server_that_never_becomes_ready_leaves_abstentions(self):
        self.prepare()
        # It hangs, or it crashes on every start. Docker's restarts are not waited for all day.
        for crashes, ready in [('', '60'), ('1', '80000')]:
            with self.subTest(crashes=crashes):
                self.log.write_text('')
                began = int(self.clock.read_text())
                result = self.run_script(PORT='1', READY_SECONDS=ready, CRASHES=crashes)
                self.assertEqual(result.returncode, 1)
                self.assertIn('did not become ready', result.stdout)
                self.assertLess(int(self.clock.read_text()) - began, 3600)
                starts = self.calls('docker run --detach')
                self.assertEqual(len(starts), 3)
                self.assertTrue(all('--restart always' in start for start in starts))
                self.assertEqual(self.passes(), [])
                self.assert_answers()

    def test_a_crash_keeps_abstentions_and_finished_articles(self):
        self.prepare()
        result = self.run_script(*self.endpoint, MODE='crash')
        self.assertEqual(result.returncode, 1)
        self.assertIn('no pass finished', result.stderr)
        self.assertEqual(len(self.passes()), 12)
        self.assert_answers()
        result = self.run_script(*self.endpoint, MODE='answer, then die')
        self.assertEqual(result.returncode, 1)
        self.assert_answers(a='An article.\n')
        # Another crash cannot take the article back.
        self.run_script(*self.endpoint, MODE='crash')
        self.assert_answers(a='An article.\n')

    def test_a_stop_signal_ends_the_harness_and_the_server(self):
        self.prepare()
        self.serve()
        process = subprocess.Popen([str(RUN), str(self.questions), str(self.answers)], env=self.env | {'MODE': 'hang'},
                                   stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        while not self.passes() and process.poll() is None:
            time.sleep(0.01)
        process.send_signal(signal.SIGTERM)
        output, _ = process.communicate(timeout=60)
        self.assertEqual(process.returncode, 143, output)
        self.assertEqual(self.calls('harness stopped'), ['harness stopped'])
        self.assertIn('docker rm -f eureka-firstproof-sglang', self.log.read_text().split('run --detach')[1])
        self.assert_answers()

    def chat(self, article, verdicts):
        """A Chat endpoint that writes ARTICLE, repairs it on request, and gives one verdict per referee session.
        Referees at full effort accept unless self.strict says otherwise. A critic finds nothing unless self.claims holds
        what the checkers make of its report. Readers who have to prove a step succeed, unless self.unproved has a word of
        their prompt in its list for this article. Their prompts go to self.proofs. An author asked for a better version of an
        accepted article has none, unless self.improves is set. A reader who sees only the article about a Lean proof misses
        nothing, unless self.written says otherwise."""
        reported = {}
        test, self.notes, self.theorems = self, [], []
        self.prompts, self.verdicts, self.strict, self.claims, self.running, self.peak = [], verdicts, [], [], None, 0
        self.second, self.proofs, self.unproved, self.improves, self.written = [], [], [], False, []
        open_requests, lock = set(), threading.Lock()

        class Chat(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                known = self.path == '/v1/loads' and test.running is not None
                self.send_response(200 if known else 404)
                self.end_headers()
                if known:
                    self.wfile.write(json.dumps({'loads': [{'num_running_reqs': test.running, 'num_waiting_reqs': 1}]}).encode())

            def do_POST(self):
                body = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
                if body['model'] == 'gone':
                    return self.send_error(404)
                prompt = body['messages'][0]['content']
                task = next((task for task in ('Split the submission', 'LEMMA: proved', 'STEP: complete', 'ANSWER: complete', 'KNOWN: right') if task in prompt), '')
                if task:
                    test.proofs.append((task, body['reasoning_effort'], prompt))
                    label, _, passes = task.partition(': ')
                    number = sum(kind in ('write', 'revise', 'improve') for kind, _, _ in test.prompts + test.proofs) - 1
                    with lock:
                        words = test.unproved[number] if number < len(test.unproved) else []
                        verdict = next((words.remove(word) or {'ANSWER': 'incomplete', 'KNOWN': 'stronger'}.get(label, 'gap') for word in words if word in prompt), passes)
                    return self.answer(f'{label}: {verdict}\nThe proof stops here.' if passes else '\n'.join(
                        f'<lemma name="Lemma {k}">\n<statement>\nLemma {k}.\n</statement>\n<proof>\nClear.\n</proof>\n</lemma>' for k in (1, 2)))
                if 'TEXT: complete' in prompt:
                    test.proofs.append(('written', body['reasoning_effort'], prompt))
                    return self.answer(f'TEXT: {test.written.pop() if test.written else "complete"}\nThe case check is only announced.')
                if '<objections>' in prompt:
                    test.proofs.append(('improve', body['reasoning_effort'], prompt))
                    return self.answer(article.replace('A proof', 'A final proof') if test.improves else 'Nothing to improve.')
                kind = ('lean' if '<theorem>' in prompt else 'team' if '<attempt ' in prompt else 'revise' if '<report>' in prompt else 'check' if '<claim>' in prompt else 'critic' if 'ERROR: found' in prompt
                        else ('second' if body['model'] == 'other' else 'strict' if body['reasoning_effort'] == 'max' else 'referee') if '<submission>' in prompt else 'repair' if '<log>' in prompt
                        else 'search' if 'searches on arXiv' in prompt else 'define' if '<question>' in prompt else 'write')
                test.prompts.append((kind, body['reasoning_effort'], prompt))
                if test.running is not None:
                    open_requests.add(self)
                    time.sleep(1)
                    test.peak = max(test.peak, len(open_requests))
                    open_requests.discard(self)
                reply = {'write': f'```latex\n{article}```', 'revise': article.replace('A proof', 'A better proof'), 'repair': prompt.partition('<document>\n')[2].partition('\n</document>')[0].replace(
                             r'\unknown', 'A repaired proof.', 1),
                         'define': '' if 'b c.tex' in prompt else test.notes.pop() if test.notes else 'A widget is a gadget.'}.get(kind)
                if kind == 'team':
                    reply = 'Established: a lemma.' if 'no notes yet' in prompt else 'Established: a second lemma.'
                elif kind == 'lean':
                    reply = f'The theorem leaves out a condition.\nVERDICT: {test.theorems.pop()}'
                elif kind == 'referee':
                    reply = f'VERDICT: {verdicts.pop(0)}\nReasons.'
                elif kind == 'strict':
                    reply = f'VERDICT: {test.strict.pop(0) if test.strict else "accept"}\nLemma 1 has a gap.'
                elif kind == 'second':
                    reply = f'VERDICT: {test.second.pop(0)}\nLemma 2 is false.'
                elif kind == 'critic':
                    verdicts_on_claim = test.claims.pop(0) if test.claims else None
                    reply = f'ERROR: {"found" if verdicts_on_claim else "none"}\nLemma {len(reported) + 2} is false.'
                    if verdicts_on_claim:
                        reported[reply.partition('\n')[2]] = verdicts_on_claim
                elif kind == 'check':
                    [verdicts_on_claim] = [v for text, v in reported.items() if text in prompt]
                    reply = f'CLAIM: {verdicts_on_claim.pop(0)}\nReasons.'
                self.answer(reply)

            def answer(self, reply):
                self.send_response(200 if self.headers['Authorization'] == 'Bearer sk-hosted-secret' else 401)
                self.end_headers()
                event = {'choices': [{'delta': {'content': reply}, 'finish_reason': 'stop'}]}
                self.wfile.write(f'data: {json.dumps(event)}\n\ndata: [DONE]\n\n'.encode())

            def log_message(self, *_):
                pass

        server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Chat)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        self.env |= {'ONESHOT': '2', 'ONESHOT_JOBS': '1'}
        return ['--base-url', f'http://127.0.0.1:{server.server_port}/v1', '--api-key-file', self.key, '--model', 'flash-x']

    def test_a_plain_answer_needs_eight_referees_and_yields_to_a_lean_proof(self):
        self.prepare(model=False)
        plain = BLANK.replace('No solution claimed.', r'A proof with {question} and \unknown \unknown')
        # The first question passes. The second loses its first sample to one vote and its second to another.
        endpoint = self.chat(plain, ['accept'] * 9 + ['reject', 'partial'])
        result = self.run_script(*endpoint, MODE='crash')
        self.assertEqual(result.returncode, 1, result.stderr)
        repaired = plain.replace(r'\unknown', 'A repaired proof.')  # one error per round
        self.assert_answers(a=repaired)
        self.assertIn('answered a.tex in plain language, without a Lean proof', result.stdout)
        self.assertIn('1 of 2 questions answered', result.stdout)
        self.assertIn(', 1 of them without a Lean proof', result.stdout)
        self.assertEqual([kind for kind, _, _ in self.prompts],
                         ['write', *['repair'] * 2, *['referee'] * 8, *['strict'] * 3, *['critic'] * 2,
                          'write', *['repair'] * 2, *['referee'] * 2,
                          'write', *['repair'] * 2, 'referee'])
        self.assertEqual({(kind, effort) for kind, effort, _ in self.prompts},
                         {('write', 'max'), ('repair', 'low'), ('referee', 'low'), ('strict', 'max'), ('critic', 'max')})
        self.assertIn('Question a.tex?', self.prompts[0][2])
        self.assertIn(r'\begin{document}', self.prompts[0][2])
        self.assertIn(repaired.strip(), self.prompts[3][2])
        texts = [result.stdout, result.stderr, *(p.read_text() for p in self.work.rglob('*') if p.is_file())]
        self.assertFalse(any('sk-hosted-secret' in text for text in texts))
        # The question stayed open for the swarm, and a rerun asks the model nothing twice.
        self.prompts.clear()
        self.assertEqual(self.run_script(*endpoint, MODE='answer').returncode, 0)
        self.assertEqual(self.prompts, [])
        self.assert_answers(a='An article.\n')

    def test_extra_articles_wait_for_room_on_the_server(self):
        endpoint = self.chat('no document', [])
        for running, after, peak in [(63, 0, 1), (62, 0, 2), (62, 60, 1)]:
            self.running, self.peak = running, 0
            out = self.root / f'out-{running}-{after}'
            subprocess.run([sys.executable, '-I', ASK, 'answer', '--questions', self.questions, '--out', out, *endpoint,
                            '--samples', '2', '--jobs', '1', '--extra-after', str(after)], check=True, capture_output=True)
            self.assertEqual(self.peak, peak)
            self.assertEqual(len(list(out.glob('samples/*/*/reply.md'))), 4)

    def test_a_confirmed_error_turns_down_an_article_that_every_referee_accepted(self):
        self.prepare(model=False)
        self.questions.joinpath('b c.tex').unlink()
        plain = BLANK.replace('No solution claimed.', 'A proof.')
        endpoint = self.chat(plain, ['accept'] * 16)
        # Two of three checkers confirm a claim about the first article. Only one confirms the claim about the second.
        self.claims.extend([['fatal', 'mistaken', 'fatal'], None, ['mistaken', 'fatal', 'repairable']])
        self.env |= {'DEFINITIONS': '1'}
        result = self.run_script(*endpoint, MODE='crash')
        self.assertEqual({p.name: p.read_text() for p in self.answers.iterdir()}, {'a.tex': plain})
        kinds = [kind for kind, _, _ in self.prompts]
        article = ['write', *['referee'] * 8, *['strict'] * 3]
        self.assertEqual((kinds[:13], kinds[18:30]), (['define', *article], article))
        for part in kinds[13:18], kinds[30:]:
            self.assertCountEqual(part, ['critic'] * 2 + ['check'] * 3)
        # Critics and checkers see the bare question.
        self.assertEqual({kind for kind, _, prompt in self.prompts if 'A widget is a gadget.' in prompt}, {'write', 'referee', 'strict'})
        self.assertRegex((self.work / 'oneshot.log').read_text(), r'a\.tex 0 turned down by critic [12]\n')
        self.assertIn('answered a.tex in plain language', result.stdout)

    def test_a_rejected_article_goes_back_to_its_author_with_the_report(self):
        self.prepare(model=False)
        self.questions.joinpath('b c.tex').unlink()
        plain = BLANK.replace('No solution claimed.', 'A proof.')
        # A quick referee turns down the first version and one at full effort the second.
        endpoint = self.chat(plain, ['accept', 'reject', *['accept'] * 16])
        self.strict.extend(['accept', 'accept', 'reject'])
        self.env |= {'ONESHOT': '1', 'REVISIONS': '2'}
        result = self.run_script(*endpoint, MODE='crash')
        better = plain.replace('A proof.', 'A better proof.')
        self.assertEqual({p.name: p.read_text() for p in self.answers.iterdir()}, {'a.tex': better})
        self.assertEqual([kind for kind, _, _ in self.prompts],
                         ['write', *['referee'] * 2, 'revise', *['referee'] * 8, *['strict'] * 3,
                          'revise', *['referee'] * 8, *['strict'] * 3, *['critic'] * 2])
        first, second = [prompt for kind, _, prompt in self.prompts if kind == 'revise']
        self.assertIn('VERDICT: reject\nReasons.', first)
        self.assertIn('A proof.', first)
        self.assertIn('Lemma 1 has a gap.', second)
        self.assertIn('A better proof.', second)
        log = (self.work / 'oneshot.log').read_text()
        for line in ['a.tex 0 turned down by referee 2', 'a.tex 0 revision 1 turned down by a referee at full effort', 'a.tex 0 revision 2 accepted']:
            self.assertIn(line, log)
        self.assertIn('answered a.tex in plain language', result.stdout)

    def test_an_article_needs_a_proof_of_every_lemma_and_of_its_hardest_step(self):
        self.prepare(model=False)
        self.questions.joinpath('b c.tex').unlink()
        endpoint = self.chat(BLANK.replace('No solution claimed.', 'A proof.'), ['accept'] * 24)
        # Two readers in a row, or two of the three readers of the hardest step. One of each is not enough.
        self.unproved.extend([['Lemma 2.'] * 2, ['STEP'] * 2, ['Lemma 1.', 'STEP']])
        self.env |= {'ONESHOT': '1', 'REVISIONS': '2', 'DEFINITIONS': '1'}
        result = self.run_script(*endpoint, MODE='crash')
        self.assertIn('answered a.tex in plain language', result.stdout)
        log = (self.work / 'oneshot.log').read_text()
        self.assertEqual(log.count('turned down by readers who had to prove a step'), 2)
        self.assertIn('a.tex 0 revision 2 accepted', log)
        reports = [prompt for kind, _, prompt in self.prompts if kind == 'revise']
        self.assertEqual([('Lemma 2' in report, 'The proof stops here.' in report) for report in reports], [(True, True), (False, True)])
        tasks = [(task, effort) for task, effort, _ in self.proofs]
        self.assertEqual({task: tasks.count(task) for task in tasks}, {
            ('Split the submission', 'low'): 3, ('LEMMA: proved', 'max'): 3 + 2 + 3, ('STEP: complete', 'max'): 9,
            ('ANSWER: complete', 'max'): 9, ('KNOWN: right', 'max'): 9, ('improve', 'max'): 1})
        # A reader of one lemma sees neither the question nor the rest of the article.
        self.assertFalse(any('Question a.tex?' in prompt or 'proof.' in prompt.partition('<lemma>')[2]
                             for task, _, prompt in self.proofs if task == 'LEMMA: proved'))

    def test_the_objections_of_single_readers_lead_to_a_better_version(self):
        self.prepare(model=False)
        self.questions.joinpath('b c.tex').unlink()
        endpoint = self.chat(BLANK.replace('No solution claimed.', 'A proof.'), ['accept'] * 8 + ['accept'] * 8 + ['reject'])
        # One reader of each article objects. The second version passes and takes the place of the first. The third fails.
        self.unproved.extend([['Lemma 2.'], ['STEP'], []])
        self.improves = True
        self.env |= {'ONESHOT': '1'}
        result = self.run_script(*endpoint, MODE='crash')
        self.assertEqual((self.answers / 'a.tex').read_text(), BLANK.replace('No solution claimed.', 'A final proof.'))
        self.assertIn('answered a.tex', result.stdout)
        reports = [prompt.partition('<objections>')[2] for kind, _, prompt in self.proofs if kind == 'improve']
        self.assertEqual([report.count('The proof stops here.') for report in reports], [1, 1])
        log = (self.work / 'oneshot.log').read_text()
        self.assertIn('a.tex 0 better version 1 accepted', log)
        self.assertIn('a.tex 0 better version 2 turned down by referee 1', log)

    def test_a_better_version_replaces_only_an_answer_in_plain_language(self):
        self.prepare(model=False)
        accepted = self.work / 'oneshot/accepted'
        for step, (plain, answer, expected) in enumerate([
                ('First.', None, 'First.'), ('Second.', 'First.', 'Second.'), ('Third.', 'With a Lean proof.', 'With a Lean proof.')]):
            accepted.mkdir(parents=True, exist_ok=True)
            (accepted / 'a.tex').write_text(plain)
            if answer and answer not in ('First.',):
                (self.answers / 'a.tex').write_text(answer)
            self.run_script(*self.endpoint, MODE='crash')
            self.assertEqual((self.answers / 'a.tex').read_text(), expected, step)

    def test_an_article_cannot_leave_a_step_to_a_program(self):
        self.prepare(model=False)
        self.questions.joinpath('b c.tex').unlink()
        endpoint = self.chat(BLANK.replace('No solution claimed.', r'A proof. \begin{verbatim}print(1)\end{verbatim}'), ['accept'] * 99)
        self.env |= {'ONESHOT': '1', 'REVISIONS': '1'}
        self.run_script(*endpoint, MODE='crash')
        self.assertEqual((self.answers / 'a.tex').read_text(), BLANK)
        self.assertEqual([kind for kind, _, _ in self.prompts], ['write', 'revise'])
        self.assertIn('Nobody has run it', self.prompts[1][2])
        self.assertIn('a.tex 0 turned down by the ban on programs', (self.work / 'oneshot.log').read_text())

    def test_an_article_has_to_give_what_the_question_asks_for(self):
        self.prepare(model=False)
        self.questions.joinpath('b c.tex').unlink()
        endpoint = self.chat(BLANK.replace('No solution claimed.', 'A proof.'), ['accept'] * 16)
        self.unproved.extend([['ANSWER'] * 2, ['ANSWER']])
        self.env |= {'ONESHOT': '1', 'REVISIONS': '1'}
        self.run_script(*endpoint, MODE='crash')
        log = (self.work / 'oneshot.log').read_text()
        self.assertIn('a.tex 0 turned down by readers who compared it with the question', log)
        self.assertIn('a.tex 0 revision 1 accepted', log)
        self.assertEqual([kind for kind, _, _ in self.prompts].count('critic'), 2)  # none for the first article

    def test_one_reader_can_say_that_a_known_theorem_is_weaker(self):
        self.prepare(model=False)
        self.questions.joinpath('b c.tex').unlink()
        endpoint = self.chat(BLANK.replace('No solution claimed.', 'A proof.'), ['accept'] * 16)
        self.unproved.extend([['KNOWN']])
        self.env |= {'ONESHOT': '1', 'REVISIONS': '1'}
        self.run_script(*endpoint, MODE='crash')
        log = (self.work / 'oneshot.log').read_text()
        self.assertIn('a.tex 0 turned down by a reader who checked the known theorems', log)
        self.assertIn('a.tex 0 revision 1 accepted', log)
        self.assertEqual([kind for kind, _, _ in self.prompts].count('critic'), 2)  # none for the first article

    def test_the_author_of_a_new_article_can_repair_a_step_that_readers_could_not_prove(self):
        self.prepare(model=False)
        self.questions.joinpath('b c.tex').unlink()
        endpoint = self.chat(BLANK.replace('No solution claimed.', 'A proof.'), ['reject'] * 2 + ['accept'] * 999)
        self.unproved.extend([[], [], ['Lemma 2.'] * 2])
        self.env |= {'ONESHOT': '1', 'REVISIONS': '1', 'TEAM_ROUNDS': '1'}
        self.run_script(*endpoint, MODE='crash')
        self.assertRegex((self.work / 'oneshot.log').read_text(), r'a\.tex round 1 team \d article \d revision 1 accepted')
        self.assertIn('A better proof.', (self.answers / 'a.tex').read_text())

    def test_two_votes_of_a_second_model_turn_an_article_down_for_good(self):
        self.prepare(model=False)
        self.questions.joinpath('b c.tex').unlink()
        plain = BLANK.replace('No solution claimed.', 'A proof.')
        endpoint = self.chat(plain, ['accept'] * 16)
        self.second.extend(['accept', 'partial', 'accept', 'reject', 'accept', 'reject', *['accept'] * 4])
        self.env |= {'REVISIONS': '1', 'SECOND_MODEL': 'other', 'DEFINITIONS': '1'}
        result = self.run_script(*endpoint, MODE='crash')
        self.assertEqual({p.name: p.read_text() for p in self.answers.iterdir()}, {'a.tex': plain})
        article = ['write', *['referee'] * 8, *['strict'] * 3, *['critic'] * 2, *['second'] * 5]
        self.assertEqual([kind for kind, _, _ in self.prompts], ['define', *article * 2])
        self.assertTrue(all('A widget is a gadget.' in prompt for kind, _, prompt in self.prompts if kind == 'second'))
        self.assertIn('a.tex 0 turned down by the second model', (self.work / 'oneshot.log').read_text())
        self.assertIn('answered a.tex in plain language', result.stdout)

    def test_a_question_whose_articles_fail_the_last_checks_three_times_gets_no_plain_answer(self):
        self.prepare(model=False)
        self.questions.joinpath('b c.tex').unlink()
        endpoint = self.chat(BLANK.replace('No solution claimed.', 'A proof.'), ['accept'] * 99)
        self.second.extend(['reject'] * 99)
        self.unproved.append(['STEP'] * 2)  # the first of the three fails here, and its author may try again
        self.env |= {'ONESHOT': '4', 'REVISIONS': '1', 'TEAM_ROUNDS': '3', 'SECOND_MODEL': 'other'}
        self.run_script(*endpoint, MODE='crash')
        self.assertEqual({p.name: p.read_text() for p in self.answers.iterdir()}, {'a.tex': BLANK})
        kinds = [kind for kind, _, _ in self.prompts]
        self.assertEqual((kinds.count('write'), kinds.count('second'), kinds.count('team'), kinds.count('revise')), (2, 10, 0, 1))
        self.assertIn('a.tex gets no answer in plain language', (self.work / 'oneshot.log').read_text())

    def test_a_second_model_that_never_answers_does_not_hold_an_article_back(self):
        self.prepare(model=False)
        self.questions.joinpath('b c.tex').unlink()
        endpoint = self.chat(BLANK.replace('No solution claimed.', 'A proof.'), ['accept'] * 8)
        code = 'import runpy, sys; sys.argv = sys.argv[1:]; m = runpy.run_path(sys.argv[0])["main"]; m.__globals__["PATIENCE"] = 0; m()'
        done = subprocess.run([sys.executable, '-c', code, str(ASK), 'answer', '--questions', str(self.questions), '--out', str(self.work / 'direct'),
                               *map(str, endpoint), '--samples', '1', '--retry-seconds', '0.1', '--second-model', 'gone'],
                              env=self.env | {'PATH': f"{self.state / 'bin'}:{self.env['PATH']}"}, capture_output=True, text=True, timeout=60)
        self.assertIn('second-0.md no reply', done.stdout, done.stderr)
        self.assertIn('a.tex 0 accepted', done.stdout)

    def test_new_articles_start_from_the_notes_on_the_failed_ones(self):
        (self.questions / 'b c.tex').unlink()
        self.prepare(model=False)
        endpoint = self.chat(BLANK.replace('No solution claimed.', 'A proof.'), ['reject'] * 17 + ['accept'] * 999)
        self.env |= {'ONESHOT': '1', 'ONESHOT_JOBS': '30', 'TEAM_ROUNDS': '9'}
        result = self.run_script(*endpoint, MODE='crash')
        self.assertIn('answered a.tex in plain language', result.stdout)
        teams = [prompt for kind, _, prompt in self.prompts if kind == 'team']
        self.assertIn('A proof.', teams[0])
        self.assertIn('VERDICT: reject\nReasons.', teams[0])
        self.assertIn('Established: a lemma.', teams[-1])
        self.assertNotIn('Established: a lemma.', teams[0])
        written = [prompt for kind, _, prompt in self.prompts if kind == 'write']
        self.assertEqual(['Established' in prompt for prompt in written[:2]], [False, True])
        self.assertIn('Established: a second lemma.', written[-1])
        self.assertFalse(any('Established' in prompt for kind, _, prompt in self.prompts if kind in ('referee', 'strict', 'critic')))
        self.assertIn('round 1 is over', (self.work / 'oneshot.log').read_text())

    def test_definition_notes_are_written_once_and_then_stay_the_same(self):
        self.prepare(model=False)
        endpoint = self.chat(BLANK, [])
        self.env |= {'ONESHOT': '1', 'DEFINITIONS': '1'}
        self.verdicts.extend(['reject'] * 2)
        for _ in range(2):
            self.assertEqual(self.run_script(*endpoint, MODE='crash').returncode, 1)
        # The second question gets an empty reply three times.
        self.assertEqual([kind for kind, _, _ in self.prompts], ['define'] * 4 + ['write', 'referee'] * 2)
        # The author and the referee of the first question see its note.
        self.assertEqual(['A widget is a gadget.' in prompt for _, _, prompt in self.prompts],
                         [False] * 4 + [True, True, False, False])
        notes = self.work / 'definitions'
        # The empty reply for the second question leaves no note.
        self.assertEqual({p.name: p.read_text() for p in notes.glob('*.md')}, {'a.md': 'A widget is a gadget.\n'})
        for args in self.passes():
            self.assertEqual(args.count('--references'), 1)
            self.assertEqual(args[args.index('--references') + 1], str(notes))
        # A run that began without notes keeps its input.
        self.answers, self.work = self.root / 'others', self.root / 'other-work'
        self.env['WORK'] = str(self.work)
        self.env['ONESHOT'] = '0'
        self.run_script(*endpoint, MODE='late', BUDGET_SECONDS='7200', DEFINITIONS='0')
        self.log.write_text('')
        self.prompts.clear()
        self.run_script(*endpoint, MODE='crash')
        self.assertEqual(self.prompts, [])
        self.assertTrue(all('--references' not in args for args in self.passes()))

    def test_several_definition_notes_are_joined(self):
        self.prepare(model=False)
        endpoint = self.chat(BLANK, ['reject'] * 2)
        self.env |= {'ONESHOT': '1', 'DEFINITIONS': '3'}
        self.notes += ['A widget is flat.', 'A widget is round.', 'A widget is a gadget.']
        self.run_script(*endpoint, MODE='crash')
        note = (self.work / 'definitions/a.md').read_text()
        self.assertEqual(re.findall('^# (Note .*)', note, re.M), [f'Note {k} of 3, written independently of the others' for k in (1, 2, 3)])
        for text in ['A widget is flat.', 'A widget is round.', 'A widget is a gadget.']:
            self.assertEqual(note.count(text), 1)
        # The author and the referee see all of them.
        self.assertEqual([kind for kind, _, prompt in self.prompts if note.strip() in prompt], ['write', 'referee'])

    def test_readers_can_hold_back_an_article_with_a_lean_proof(self):
        self.prepare(model=False)
        endpoint = self.chat(BLANK, [])
        self.env |= {'LEAN_READERS': '3', 'ONESHOT': '0', 'MODE': 'answer'}
        digest = hashlib.sha256(b'An article.\n').hexdigest()
        # The stub harness ends at once. Nobody has read its theorem by then, and most Lean answers are right.
        self.run_script(*endpoint)
        self.assert_answers(a='An article.\n')
        for verdict, answer in [('gap', BLANK), ('ok', 'An article.\n')]:
            self.answers, self.work = self.root / verdict, self.root / f'{verdict}-work'
            self.env['WORK'] = str(self.work)
            (self.work / 'lean').mkdir(parents=True)
            (self.work / f'lean/{digest}.{verdict}').touch()
            self.run_script(*endpoint)
            self.assert_answers(a=answer)

    def test_a_thin_article_with_a_lean_proof_yields_to_a_plain_one(self):
        self.prepare(model=False)
        endpoint = self.chat(BLANK, [])
        self.env |= {'LEAN_READERS': '3', 'ONESHOT': '0', 'MODE': 'answer'}
        digest = hashlib.sha256(b'An article.\n').hexdigest()
        for case, (thin, before, after) in enumerate([(True, 'Plain.\n', 'Plain.\n'), (False, 'Plain.\n', 'An article.\n'),
                                                      (True, None, 'An article.\n')]):
            self.answers, self.work = self.root / f'thin-{case}', self.root / f'thin-{case}-work'
            self.env['WORK'] = str(self.work)
            for path in 'lean', 'oneshot/accepted':
                (self.work / path).mkdir(parents=True)
            for mark in ['ok'] + ['thin'] * thin:
                (self.work / f'lean/{digest}.{mark}').touch()
            plain = self.work / 'oneshot/accepted/a.tex'
            if before:
                plain.write_text(before)
            self.run_script(*endpoint)
            self.assert_answers(a=after)
        # The question stays open, so an answer in plain language that comes later takes the place of the thin article.
        plain.write_text('Plain.\n')
        self.run_script(*endpoint)
        self.assert_answers(a='Plain.\n')

    def test_most_readers_have_to_find_a_gap_in_a_theorem(self):
        endpoint = self.chat(BLANK, [])
        notes, out, review = self.root / 'notes', self.root / 'lean', self.root / 'review'
        for path in notes, review:
            path.mkdir()
        (notes / 'a.md').write_text('A widget is flat.')
        (review / 'packet.json').write_text(json.dumps({'question': 'Q', 'background': ['old note'], 'targets': ['Swarm.proposal'],
                                                         'compact': ['theorem proposal : True'], 'proof': 'by trivial'}))
        entry = lambda digest: {'status': 'verified', 'proof_review': str(review / 'decision.json'),
                                'writeup': {'status': 'draft', 'tex_sha256': digest, 'review': str(self.root / f'{digest}/referee.json')}}
        results = self.root / 'results.json'
        for article, verdicts, written, mark in [('One.', ['faithful', 'gap', 'faithful'], ['missing', 'complete', 'complete'], ['ok']),
                                                 ('Two.', ['gap', 'faithful', 'gap'], [], ['gap']),
                                                 ('Three.', ['faithful'] * 3, ['missing', 'complete', 'missing'], ['ok', 'thin'])]:
            digest = hashlib.sha256(article.encode()).hexdigest()
            build = self.root / digest / 'build-a'
            build.mkdir(parents=True)
            (build / 'main.tex').write_text(article)
            self.theorems += verdicts
            self.written += written
            results.write_text(json.dumps({'a.tex': entry(digest), 'b c.tex': {'status': 'error'}}))
            process = subprocess.Popen([sys.executable, '-I', str(ASK), 'lean', '--questions', str(self.questions), '--out', str(out / digest),
                                        '--results', str(results), '--notes', str(notes), '--samples', '3', *map(str, endpoint)],
                                       stdout=subprocess.PIPE, text=True)
            self.addCleanup(process.stdout.close)
            try:
                end = time.monotonic() + 30
                while not any((out / digest / f'{digest}.{last}').exists() for last in ('ok', 'gap')) and time.monotonic() < end:
                    time.sleep(0.05)
            finally:
                process.kill()
                process.wait()
            self.assertEqual(sorted(path.name for path in (out / digest).glob(f'{digest}.*')), [f'{digest}.{m}' for m in mark])
            alone = [prompt for kind, _, prompt in self.proofs if article in prompt]
            self.assertEqual(len(alone), 3)
            for prompt in alone:
                self.assertIn('Question a.tex?', prompt)
                self.assertNotIn('A widget is flat.', prompt)
                self.assertNotIn('theorem proposal', prompt)
        for kind, effort, prompt in self.prompts:
            self.assertEqual((kind, effort), ('lean', 'max'))
            self.assertIn('Question a.tex?', prompt)
            self.assertIn('A widget is flat.', prompt)
            self.assertIn('theorem proposal : True', prompt)
            self.assertNotIn('by trivial', prompt)
            self.assertNotIn('old note', prompt)

    def test_an_attempt_reads_the_papers_that_are_there(self):
        self.prepare(model=False)
        endpoint = self.chat(BLANK, ['reject'] * 2)
        self.env |= {'ONESHOT': '1', 'PAPERS': '1'}
        quoted = self.work / 'papers/a.md'
        quoted.parent.mkdir(parents=True)
        quoted.write_text('Theorem 1. Every widget is flat.')
        self.assertIn('no index of arXiv', self.run_script(*endpoint, MODE='crash').stdout)
        # The stub names no searches, so nothing leaves the machine.
        plain = [(kind, 'Every widget is flat.' in prompt) for kind, _, prompt in self.prompts if kind != 'search']
        self.assertEqual(plain, [('write', True), ('referee', True), ('write', False), ('referee', False)])
        self.assertIn('search', [kind for kind, _, _ in self.prompts])

    def test_plain_answers_are_off_by_default(self):
        self.prepare(model=False)
        endpoint = self.chat(BLANK, [])
        del self.env['ONESHOT']
        self.assertNotIn('without a Lean proof', self.run_script(*endpoint, MODE='crash').stdout)
        self.assertEqual(self.prompts, [])
        self.assert_answers()

    def test_an_endpoint_replaces_the_local_server(self):
        self.prepare(model=False)
        result = self.run_script(*self.endpoint, MODE='answer')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assert_answers(a='An article.\n')
        self.assertEqual(self.calls('docker run'), [])
        args = self.passes()[0]
        for flag, value in [('--base-url', 'https://models.example/v1'), ('--api-key-file', str(self.key)),
                            ('--model', 'flash-x'), ('--wire-api', 'chat'), ('--effort', 'max'), ('--seeds', '1')]:
            self.assertEqual(args[args.index(flag) + 1], value)
        self.assertEqual(json.loads((self.work / 'planner.json').read_text())['model'], 'flash-x')
        texts = [result.stdout, result.stderr, self.log.read_text()]
        texts += [p.read_text() for p in self.work.rglob('*') if p.is_file()]
        self.assertFalse(any('sk-hosted-secret' in text for text in texts))
        self.assertEqual(self.run_script(*self.endpoint[:4]).returncode, 2)
        self.key.write_text('')
        self.assertIn('cannot read a key', self.run_script(*self.endpoint).stderr)

    def test_inputs_are_checked_and_pinned(self):
        self.prepare()
        (self.questions / 'b c.tex').write_bytes(b'\xff\xfe')
        result = self.run_script(*self.endpoint, MODE='answer')
        self.assertIn('skipping b c.tex', result.stderr)
        self.assertEqual([p.name for p in (self.work / 'questions').iterdir()], ['a.tex'])
        self.assert_answers(a='An article.\n')
        (self.questions / 'a.tex').write_text('Another question?\n')
        self.assertIn('questions changed', self.run_script(*self.endpoint).stderr)
        self.assertIn('separate directory', self.script(RUN, self.questions, self.questions).stderr)
        (self.answers / 'z.tex').touch()
        self.assertIn('matches no question', self.run_script(*self.endpoint).stderr)

    def test_the_harness_has_every_flag_the_script_passes(self):
        # The stub accepts anything, so compare with the command-line definitions.
        self.prepare()
        self.run_script(*self.endpoint, MODE='crash')
        source = ''.join((ROOT / 'harness/src' / name).read_text()
                         for name in ['main.rs', 'swarm.rs', 'swarm/latex/mod.rs'])
        flags = {arg.split('=')[0] for arg in self.passes()[0] if arg.startswith('--')}
        self.assertGreater(len(flags), 15)
        for flag in flags:
            self.assertRegex(source, rf'\n    (pub )?{re.escape(flag[2:].replace("-", "_"))}: ')


class Prepare(Scripts):
    def setUp(self):
        super().setUp()
        self.work = self.state / 'warm-up'
        self.env |= {'WORK': str(self.work), 'GPU_COUNT': '0'}
        self.env['BEAM_REV'] = '0123456789abcdef0123456789abcdef01234567'
        # Each archive holds the program its real counterpart installs.
        tool = '#!/bin/sh\necho "$(basename "$0") $*" >> "$LOG"\n'
        program(self.root / 'tool', tool)
        install = (tool + 'mkdir -p "$CARGO_HOME/bin" "$ELAN_HOME/bin"\n'
                   + f'cp {self.root}/tool "$CARGO_HOME/bin/rustup"\ncp {self.root}/tool "$ELAN_HOME/bin/elan"\n')
        (self.root / 'rustup-init').write_text(install)
        for name, text in [('elan-init', install), ('tectonic', tool)]:
            with tarfile.open(self.root / f'{name}.tar.gz', 'w:gz') as archive:
                entry = tarfile.TarInfo(name)
                entry.size, entry.mode = len(text), 0o755
                archive.addfile(entry, io.BytesIO(text.encode()))
        program(self.stubs / 'curl', f'''#!/bin/bash
case "$*" in *127.0.0.1*) exec /usr/bin/curl "$@" ;; esac
echo "curl $*" >> "$LOG"
for url; do :; done
while [ "$1" != --output ]; do shift; done
case "$url" in *rustup*) cp {self.root}/rustup-init "$2" ;; *elan*) cp {self.root}/elan-init.tar.gz "$2" ;;
    *) cp {self.root}/tectonic.tar.gz "$2" ;; esac
''')
        program(self.stubs / 'sha256sum', '#!/bin/sh\n[ "$1" = --check ] || exec /usr/bin/sha256sum "$@"\ncat >> "$LOG"\n')
        program(self.root / 'harness', HARNESS)
        program(self.stubs / 'cargo', f'''#!/bin/sh
mkdir -p "$CARGO_TARGET_DIR/debug"
cp {self.root}/harness "$CARGO_TARGET_DIR/debug/harness"
cp {self.root}/harness "$CARGO_TARGET_DIR/debug/eureka-detector"
''')
        program(self.stubs / 'git', '#!/bin/sh\n[ "$1" = submodule ] || echo 0123456789abcdef0123456789abcdef01234567\n')
        program(self.stubs / 'python3', f'''#!/bin/bash
[ "$1 $2" = '-m venv' ] || exec {sys.executable} "$@"
mkdir -p "$3/bin"
printf '#!/bin/sh\\n' > "$3/bin/pip"
printf '#!/bin/sh\\necho "hf $*" >> "$LOG"\\n[ -z "$OFFLINE" ] || exit 1\\nwhile [ "$1" != --local-dir ]; do shift; done\\nmkdir -p "$2" && echo weights > "$2/model.safetensors"\\n' > "$3/bin/hf"
chmod +x "$3"/bin/*
''')

    def test_a_failed_download_resumes_and_the_manifest_comes_last(self):
        result = self.script(PREPARE, OFFLINE='1')
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse((self.state / 'manifest.json').exists())
        result = self.script(PREPARE)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('the first run has to compile the kernels', result.stdout)
        manifest = json.loads((self.state / 'manifest.json').read_text())
        model = manifest['model']
        self.assertTrue((self.state / model['path'] / 'model.safetensors').is_file())
        self.assertTrue(model['path'].endswith(model['revision']))
        self.assertEqual(manifest['lean'], (ROOT / 'examples/simple/lean-toolchain').read_text().strip())
        self.assertEqual(subprocess.run(['/usr/bin/sha256sum', '--check', '--quiet', 'SHA256SUMS',
                                         model['path'] + '.sha256'], cwd=self.state).returncode, 0)
        for once in ['curl', 'docker build', 'docker pull']:
            self.assertEqual(len(self.calls(once)), len(set(self.calls(once))), once)
        self.assertEqual(len(self.calls('docker save')), 2)
        self.assertEqual(len(self.calls('hf download')), 2)

    def test_the_target_machine_compiles_the_kernels_once(self):
        self.serve()
        for _ in range(2):
            result = self.script(PREPARE, GPU_COUNT='8')
            self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('kernels are already cached', result.stdout)
        launch, = self.calls('docker run --detach')
        self.assertIn(f'--volume {self.state}/server-cache:/root/.cache ', launch)
        self.assertIn('docker rm -f eureka-firstproof-sglang', self.log.read_text().split('run --detach')[1])
        self.assertFalse((self.work / 'server/key').exists())
        # A server that does not start here will not start for the run either.
        (self.state / 'warmed').unlink()
        result = self.script(PREPARE, GPU_COUNT='8', PORT='1', READY_SECONDS='60')
        self.assertEqual(result.returncode, 1)
        self.assertIn('did not become ready', result.stdout)

    def test_an_endpoint_needs_no_weights_and_a_model_needs_pinned_revisions(self):
        result = self.script(PREPARE, '--hosted')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIsNone(json.loads((self.state / 'manifest.json').read_text())['model'])
        self.assertEqual(self.calls('hf') + self.calls('docker pull'), [])
        for name, value in [('MODEL_REVISION', 'main'), ('SGLANG_SOURCE', 'lmsysorg/sglang:latest')]:
            self.assertNotEqual(self.script(PREPARE, **{name: value}).returncode, 0)


if __name__ == '__main__':
    unittest.main()
