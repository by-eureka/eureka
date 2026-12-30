#!/usr/bin/env python3
"""Answer First Proof's input.json inside the submission container (harness/deploy/first-proof.Dockerfile).

    first-proof.py INPUT.json OUTPUT_DIR

OUTPUT_DIR gets one <id>.tex per problem from the first second on: "No solution claimed." until an article passes
its checks. It also gets tokens.jsonl (one line per model call: step, model, provider, input, cached, output and
reasoning tokens, and the provider's own usage report), progress.json (rewritten every minute) and run.log.

The work is done by firstproof-run.sh. Its model calls go through a proxy in this process. The proxy listens on
127.0.0.1 only, and it alone holds the provider's key. It pins the host, limits the calls at once, repeats a call that
the provider turned away, and writes tokens.jsonl.

Settings (environment):
  API_KEY       key for BASE_URL (required). OPENROUTER_API_KEY works too
  BASE_URL      Chat Completions endpoint (default https://openrouter.ai/api/v1)
  MODEL         model identifier there (default deepseek/deepseek-v4.1-flash-1214)
  PROVIDER      the OpenRouter host to use, for example deepinfra/fp8, or several with commas, tried in this order
                (default: any host). It must allow replies of 262,144 tokens
  SECOND_MODEL  another model there that reads each article in plain language before it counts (default z-ai/glm-5.3-flash).
                Set it to nothing to go without
  SECOND_PROVIDER  the OpenRouter host for that model, written like PROVIDER (default: any host)
  MAX_REQUESTS  model calls at once (default 96)
  HOURS         wall clock for everything (default 23.5, so that the last answers are out before the 24-hour limit)
  ONESHOT_JOBS  articles at once (default five eighths of MAX_REQUESTS)
  JOBS, SEEDS, ONESHOT, REVISIONS, TEAM_ROUNDS, PAPERS, DEFINITIONS, LEAN_READERS, EFFORT, ...   as in firstproof-run.sh
"""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import hmac
import json
import os
from pathlib import Path
import random
import secrets
import signal
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request

SCRIPTS = Path(__file__).resolve().parent
BLANK = (SCRIPTS.parent / 'examples/firstproof/blank.tex').read_text()
ALIAS, SECOND = 'deepseek-flash', 'second-model'  # what the harness calls the models
RETRY_SECONDS = 1200          # how long the proxy keeps trying before the caller sees the error
# OpenRouter sends 402 also while the running calls fill the spending budget, and 404 while the pinned host is away.
RETRIED = {401, 402, 404, 408, 409, 425, 429, 500, 502, 503, 504, 520, 522, 524, 529}
MIRROR, HEARTBEAT, REMIND = 10, 60, 60
DEFAULTS = {'JOBS': '20', 'SEEDS': '3', 'DEFINITIONS': '3', 'LEAN_READERS': '3', 'ONESHOT': '8', 'REVISIONS': '2', 'TEAM_ROUNDS': '40',
            'SECOND_MODEL': 'z-ai/glm-5.3-flash', 'PAPERS': '1', 'MAX_REQUESTS': '96'}


def save(path, text):
    part = path.with_name(f'.{path.name}.part')
    part.write_text(text)
    part.replace(path)


def stamp():
    return time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime())


class Upstream:
    """The provider, with the counters that progress.json shows."""

    def __init__(self, env, log):
        self.key = env.get('API_KEY') or env.get('OPENROUTER_API_KEY') or sys.exit('set API_KEY')
        self.url = env.get('BASE_URL', 'https://openrouter.ai/api/v1').rstrip('/')
        self.model = env.get('MODEL', 'deepseek/deepseek-v4.1-flash-1214')
        self.provider = env.get('PROVIDER', '')
        self.second, self.second_provider = env.get('SECOND_MODEL', ''), env.get('SECOND_PROVIDER', '')
        self.limit = int(env.get('MAX_REQUESTS', '96'))
        self.slots = threading.Semaphore(self.limit)
        self.log, self.lock = open(log, 'a', buffering=1), threading.Lock()
        self.running = self.waiting = 0
        self.refused, self.told = None, 0  # what the provider said last, and when to print that again
        self.total = {'calls': 0, 'failed': 0, 'retries': 0, 'input_tokens': 0, 'cached_tokens': 0, 'output_tokens': 0,
                      'reasoning_tokens': 0, 'cost': 0.0}

    def count(self, **changes):
        with self.lock:
            for name, change in changes.items():
                if name in self.total:
                    self.total[name] += change
                else:
                    setattr(self, name, getattr(self, name) + change)

    def body(self, request):
        request['model'], provider = self.route(request.get('model'))
        if request.get('stream'):
            request['stream_options'] = {'include_usage': True}
        if 'openrouter.ai' in self.url:
            request['usage'] = {'include': True}
            if provider:
                request['provider'] = {'order': provider.split(','), 'allow_fallbacks': False}
        return json.dumps(request).encode()

    def route(self, alias):
        """The model behind a name that the harness uses, and its host."""
        return (self.second, self.second_provider) if alias == SECOND else (self.model, self.provider)

    def refuse(self, reason):
        """A call that is repeated. A wrong key or an empty account has to show at once, not after 20 minutes."""
        self.count(retries=1)
        with self.lock:
            self.refused, now = f'{stamp()} {reason}', time.monotonic()
            if tell := now > self.told:
                self.told = now + REMIND
        if tell:
            print(stamp(), f'the provider answered {reason}, trying again', flush=True)

    def open(self, body):
        """The open response. A call the provider turned away is repeated, because nothing was generated yet."""
        end, wait = time.monotonic() + RETRY_SECONDS, 2
        while True:
            request = urllib.request.Request(self.url + '/chat/completions', body, {
                'Authorization': f'Bearer {self.key}', 'Content-Type': 'application/json', 'Accept': 'text/event-stream'})
            try:
                return urllib.request.urlopen(request, timeout=1800)
            except urllib.error.HTTPError as error:
                if error.code not in RETRIED or time.monotonic() > end:
                    raise
                after, reason = error.headers.get('Retry-After', ''), f'HTTP {error.code}'
                error.close()
            except OSError as error:
                if time.monotonic() > end:
                    raise
                after, reason = '', type(error).__name__
            self.refuse(reason)
            time.sleep(min(int(after), 120) if after.isdigit() else wait * random.uniform(0.5, 1.5))
            wait = min(wait * 2, 60)

    def record(self, step, started, usage, provider, model, status, alias):
        usage, (asked, host) = usage or {}, self.route(alias)
        prompt, completion = usage.get('prompt_tokens_details') or {}, usage.get('completion_tokens_details') or {}
        tokens = {'input_tokens': usage.get('prompt_tokens') or 0,
                  'cached_tokens': prompt.get('cached_tokens') or usage.get('prompt_cache_hit_tokens') or 0,
                  'output_tokens': usage.get('completion_tokens') or 0,
                  'reasoning_tokens': completion.get('reasoning_tokens') or usage.get('reasoning_tokens') or 0}
        self.count(calls=1, failed=status != 'ok', cost=usage.get('cost') or 0, **tokens)
        line = json.dumps({'timestamp_utc': stamp(), 'seconds': round(time.time() - started, 1), 'step': step,
                           'model': model or asked, 'provider': provider or host or self.url,
                           'status': status, **tokens, 'provider_usage': usage})
        with self.lock:
            self.log.write(line + '\n')


def handler(upstream, token):
    class Proxy(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def allowed(self):
            sent = self.headers.get('Authorization', '')
            if hmac.compare_digest(sent.encode(), f'Bearer {token}'.encode()):
                return True
            self.answer(401, {'error': 'unauthorized'})
            return False

        def answer(self, status, value):
            data = json.dumps(value).encode()
            self.send_response(status)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def do_GET(self):
            if self.allowed():
                # firstproof-ask.py starts extra articles below 64 requests, on a server that has room for 96.
                scale = 96 / upstream.limit
                self.answer(200, {'loads': [{'num_running_reqs': upstream.running * scale, 'num_waiting_reqs': upstream.waiting * scale}]})

        def do_POST(self):
            if not self.allowed():
                return
            request = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
            step, started = self.headers.get('X-Step', 'swarm'), time.time()
            upstream.count(waiting=1)
            with upstream.slots:
                upstream.count(waiting=-1, running=1)
                try:
                    self.forward(step, started, request.get('model'), upstream.body(request))
                finally:
                    upstream.count(running=-1)

        def forward(self, step, started, alias, body):
            usage = provider = model = failed = None
            try:
                response = upstream.open(body)
            except urllib.error.HTTPError as error:
                text = error.read(4000).decode(errors='replace').replace(upstream.key, '[key]')
                upstream.record(step, started, None, None, None, f'HTTP {error.code}', alias)
                print(stamp(), step, f'HTTP {error.code}', text[:500], flush=True)
                return self.answer(error.code, {'error': {'code': error.code, 'message': text}})
            except OSError as error:
                upstream.record(step, started, None, None, None, type(error).__name__, alias)
                return self.answer(502, {'error': {'code': 502, 'message': type(error).__name__}})
            status = 'cut off'
            with response:
                self.send_response(200)
                self.send_header('Content-Type', response.headers.get('Content-Type', 'text/event-stream'))
                self.end_headers()  # HTTP/1.0: the end of the connection ends the stream
                try:
                    for line in response:
                        self.wfile.write(line)
                        if line.strip():
                            self.wfile.flush()
                        # Only the last events carry a usage report or an error. Skip the work for all the others.
                        if b'"usage"' in line or b'"error"' in line or provider is None and line.startswith(b'data: {'):
                            try:
                                event = json.loads(line.removeprefix(b'data:'))
                            except ValueError:
                                continue
                            provider, model = event.get('provider') or provider or '', event.get('model') or model
                            usage = event.get('usage') or usage
                            if isinstance(event.get('error'), dict):
                                failed = f"error {event['error'].get('code')}"
                    status = failed or ('ok' if usage else 'no usage')
                except OSError:
                    pass  # either side hung up, and the caller repeats the call if it still needs it
            upstream.record(step, started, usage, provider, model, status, alias)

    return Proxy


def main():
    source, output = Path(sys.argv[1]), Path(sys.argv[2])
    env = {**DEFAULTS, **os.environ}
    # An article mostly has one call open at a time. The rest is for the proof search and for readers who work side by side.
    env.setdefault('ONESHOT_JOBS', str(max(int(env['MAX_REQUESTS']) * 5 // 8, 1)))
    clock = time.time()
    output.mkdir(parents=True, exist_ok=True)
    problems = json.loads(source.read_text())['problems']
    # The model sees neutral names. An id becomes a file name, so it must not leave the directory.
    names = {f'problem-{number:02d}.tex': str(problem['id']) for number, problem in enumerate(problems, 1)}
    for problem in names.values():
        if not problem or problem.startswith('.') or '/' in problem:
            sys.exit(f'unusable problem id {problem!r}')
        if not (output / f'{problem}.tex').exists():
            save(output / f'{problem}.tex', BLANK)

    work = Path(env.get('WORK_ROOT', '/var/tmp/eureka'))
    work.mkdir(mode=0o700, parents=True, exist_ok=True)
    (work / 'questions').mkdir(exist_ok=True)
    for name, problem in zip(names, problems):
        (work / 'questions' / name).write_text(problem['latex'])
    upstream, token = Upstream(env, output / 'tokens.jsonl'), secrets.token_hex(32)
    server = ThreadingHTTPServer(('127.0.0.1', 0), handler(upstream, token))
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()
    # A directory of its own, because proof attempts and checks may pass through the parents of theirs.
    private = tempfile.TemporaryDirectory(prefix='eureka-key-')
    key = Path(private.name) / 'key'
    key.touch(mode=0o600)
    key.write_text(token)

    # The provider's key stays in this process.
    child_env = {name: value for name, value in env.items() if name not in ('API_KEY', 'OPENROUTER_API_KEY')}
    child_env.update(BEAM_IMAGE='local', WORK=str(work / 'work'), SECOND_MODEL=SECOND if env['SECOND_MODEL'] else '',
                     BUDGET_SECONDS=str(int(float(env.get('HOURS', '23.5')) * 3600)))
    command = ['bash', str(SCRIPTS / 'firstproof-run.sh'), '--base-url', f'http://127.0.0.1:{server.server_port}/v1',
               '--api-key-file', str(key), '--model', ALIAS, str(work / 'questions'), str(work / 'answers')]
    end = clock + int(child_env['BUDGET_SECONDS'])
    stop = threading.Event()
    for number in (signal.SIGTERM, signal.SIGINT):
        signal.signal(number, lambda *_: stop.set())

    def mirror():
        for name, problem in names.items():
            found, target = work / 'answers' / name, output / f'{problem}.tex'
            if found.exists() and (text := found.read_text()) and text != target.read_text():
                save(target, text)

    def progress(status):
        answered = sum((output / f'{problem}.tex').read_text() != BLANK for problem in names.values())
        with upstream.lock:
            total = {**upstream.total, 'cost': round(upstream.total['cost'], 2)}
        save(output / 'progress.json', json.dumps({
            'timestamp_utc': stamp(), 'status': f'{answered}/{len(names)} solutions written, {status}',
            'hours': round((time.time() - clock) / 3600, 2), 'calls_running': upstream.running,
            'calls_waiting': upstream.waiting, 'last_refusal': upstream.refused, **total}, indent=1) + '\n')

    log = open(output / 'run.log', 'a', buffering=1)
    child, beat = None, 0
    while not stop.is_set() and time.time() < end:
        if child is None:
            child = subprocess.Popen(command, env=child_env, stdin=subprocess.DEVNULL, stdout=log, stderr=log,
                                     start_new_session=True)
        elif child.poll() is not None:
            if child.returncode == 0:
                break
            print(stamp(), f'the run ended with status {child.returncode}, starting it again', file=log)
            stop.wait(60)
            child = None
            continue
        mirror()
        if time.time() > beat + HEARTBEAT:
            beat = time.time()
            progress('working')
        stop.wait(MIRROR)
    if child is not None and child.poll() is None:
        child.terminate()  # it copies the last finished articles
        try:
            child.wait(90 if not stop.is_set() else 8)
        except subprocess.TimeoutExpired:
            os.killpg(child.pid, signal.SIGKILL)
    mirror()
    progress('finished')


if __name__ == '__main__':
    main()
