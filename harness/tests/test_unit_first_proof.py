"""scripts/first-proof.py: the proxy that holds the provider's key, and the files that First Proof reads."""
import contextlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import importlib.util
import io
import json
import os
from pathlib import Path
import secrets
import signal
import subprocess
import sys
import tempfile
import threading
import time
import unittest
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / 'scripts/first-proof.py'
spec = importlib.util.spec_from_file_location('first_proof', SCRIPT)
driver = importlib.util.module_from_spec(spec)
spec.loader.exec_module(driver)
USAGE = {'prompt_tokens': 70, 'completion_tokens': 9, 'cost': 0.25, 'prompt_tokens_details': {'cached_tokens': 60},
         'completion_tokens_details': {'reasoning_tokens': 5}}


class Provider(BaseHTTPRequestHandler):
    """Turns the first call away, then streams."""
    seen, replies = [], []

    def log_message(self, *_):
        pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        self.seen.append((self.headers['Authorization'], body))
        status = self.replies.pop(0) if self.replies else 200
        if status not in (200, 200.5):
            self.send_response(status)
            self.send_header('Retry-After', '0')
            self.end_headers()
            self.wfile.write(b'no: ' + self.headers['Authorization'].encode())
            return
        self.send_response(200)
        self.send_header('Content-Type', 'text/event-stream')
        self.end_headers()
        if status == 200.5:  # OpenRouter's error in the middle of a stream
            event = {'error': {'code': 502, 'message': 'gone'}, 'choices': [{'delta': {'content': ''}, 'finish_reason': 'error'}]}
            self.wfile.write(b'data: ' + json.dumps(event).encode() + b'\n\n')
            return
        for event in [{'provider': 'HostA', 'model': 'm-1', 'choices': [{'delta': {'content': 'hi'}}]},
                      {'choices': [], 'usage': USAGE}]:
            self.wfile.write(b'data: ' + json.dumps(event).encode() + b'\n\n')
        self.wfile.write(b'data: [DONE]\n\n')


def serve(handler):
    server = ThreadingHTTPServer(('127.0.0.1', 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server, f'http://127.0.0.1:{server.server_port}'


class ProxyTest(unittest.TestCase):
    def setUp(self):
        Provider.seen, Provider.replies = [], []
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.log = Path(self.temp.name, 'tokens.jsonl')
        provider, url = serve(Provider)
        self.upstream = driver.Upstream({'API_KEY': 'provider-key', 'BASE_URL': url, 'MODEL': 'real-model', 'SECOND_MODEL': 'other-model'}, self.log)
        proxy, self.url = serve(driver.handler(self.upstream, 'local-token'))
        for server in (provider, proxy):
            self.addCleanup(server.server_close)
            self.addCleanup(server.shutdown)

    def call(self, token='local-token', model='alias'):
        request = urllib.request.Request(self.url + '/v1/chat/completions', json.dumps(
            {'model': model, 'stream': True, 'messages': []}).encode(),
            {'Authorization': f'Bearer {token}', 'X-Step': 'samples/1/vote-0'})
        return urllib.request.urlopen(request, timeout=20).read().decode()

    def lines(self):
        return [json.loads(line) for line in self.log.read_text().splitlines()]

    def test_a_call_is_repeated_logged_and_sent_with_the_providers_key_and_model(self):
        Provider.replies = [429, 402, 503]
        self.assertIn('[DONE]', self.call())
        self.assertEqual([key for key, _ in Provider.seen], ['Bearer provider-key'] * 4)
        self.assertEqual(Provider.seen[-1][1]['model'], 'real-model')
        self.assertTrue(Provider.seen[-1][1]['stream_options']['include_usage'])
        [line] = self.lines()
        self.assertEqual([line[k] for k in ('step', 'model', 'provider', 'status')],
                         ['samples/1/vote-0', 'm-1', 'HostA', 'ok'])
        self.assertEqual([line[k] for k in ('input_tokens', 'cached_tokens', 'output_tokens', 'reasoning_tokens')],
                         [70, 60, 9, 5])
        self.assertEqual(line['provider_usage'], USAGE)
        self.assertEqual((self.upstream.total['retries'], self.upstream.total['cost'], self.upstream.running), (3, 0.25, 0))

    def test_the_second_model_has_its_own_name_and_host(self):
        Provider.replies = [400]
        with self.assertRaises(urllib.error.HTTPError):
            self.call(model='second-model')
        self.call()
        self.assertEqual([body['model'] for _, body in Provider.seen], ['other-model', 'real-model'])
        self.assertEqual([line['model'] for line in self.lines()], ['other-model', 'm-1'])
        upstream = driver.Upstream({'API_KEY': 'k', 'PROVIDER': 'a', 'SECOND_MODEL': 'other', 'SECOND_PROVIDER': 'b'}, self.log)
        self.assertEqual(json.loads(upstream.body({'model': 'second-model'}))['provider']['order'], ['b'])
        self.assertEqual(json.loads(upstream.body({'model': 'alias'}))['provider']['order'], ['a'])

    def test_a_wrong_key_shows_at_once_and_then_once_a_minute(self):
        Provider.replies = [401, 401, 402]
        with contextlib.redirect_stdout(io.StringIO()) as shown:
            self.call()
        self.assertRegex(shown.getvalue(), r'^\S+Z the provider answered HTTP 401, trying again\n$')
        self.assertRegex(self.upstream.refused, r'^\S+Z HTTP 402$')

    def test_an_error_inside_a_stream_is_passed_on_and_logged(self):
        Provider.replies = [200.5]
        self.assertIn('"finish_reason": "error"', self.call())
        self.assertEqual([line['status'] for line in self.lines()], ['error 502'])

    def test_a_refusal_reaches_the_caller_without_the_key(self):
        Provider.replies = [400]
        with self.assertRaises(urllib.error.HTTPError) as caught:
            self.call()
        self.assertEqual(caught.exception.code, 400)
        self.assertNotIn('provider-key', caught.exception.read().decode())
        self.assertEqual([line['status'] for line in self.lines()], ['HTTP 400'])
        self.assertNotIn('provider-key', self.log.read_text())

    def test_nothing_is_forwarded_without_the_local_token(self):
        with self.assertRaises(urllib.error.HTTPError) as caught:
            self.call('provider-key')
        self.assertEqual((caught.exception.code, Provider.seen), (401, []))

    def test_the_load_is_scaled_to_the_calls_that_the_provider_allows(self):
        self.upstream.limit, self.upstream.running, self.upstream.waiting = 24, 10, 5
        request = urllib.request.Request(self.url + '/v1/loads', headers={'Authorization': 'Bearer local-token'})
        self.assertEqual(json.load(urllib.request.urlopen(request, timeout=20)), {'loads': [{'num_running_reqs': 40, 'num_waiting_reqs': 20}]})

    def test_an_openrouter_call_names_one_host_and_no_fallback(self):
        upstream = driver.Upstream({'API_KEY': 'k', 'PROVIDER': 'deepinfra/fp8'}, self.log)
        body = json.loads(upstream.body({'stream': True}))
        self.assertEqual(body['provider'], {'order': ['deepinfra/fp8'], 'allow_fallbacks': False})
        upstream.provider = 'deepinfra/fp8,parasail/fp8'
        self.assertEqual(json.loads(upstream.body({}))['provider']['order'], ['deepinfra/fp8', 'parasail/fp8'])


class DriverTest(unittest.TestCase):
    def test_every_problem_has_an_answer_from_the_start_and_after_a_stop(self):
        """A stand-in for firstproof-run.sh answers one problem. The stop comes while it still works."""
        provider_key = secrets.token_hex(16)
        with tempfile.TemporaryDirectory() as temp:
            temp = Path(temp)
            (temp / 'scripts').mkdir()
            (temp / 'examples').symlink_to(ROOT / 'examples')
            (temp / 'scripts/first-proof.py').write_text(SCRIPT.read_text())
            (temp / 'scripts/firstproof-run.sh').write_text(
                'env > "$WORK.env"; echo "$@" > "$WORK.args"; for a; do last=$a; done; mkdir -p "$last"; sleep 1\n'
                'echo "an article" > "$last/problem-02.tex"; exec sleep 60\n')
            (temp / 'input.json').write_text(json.dumps({'problems': [{'id': i, 'latex': 'Prove it.'} for i in ('a-1', 'b.2')]}))
            env = {**os.environ, 'API_KEY': provider_key, 'WORK_ROOT': str(temp / 'w'), 'BASE_URL': 'http://127.0.0.1:9',
                   'MAX_REQUESTS': '20'}
            run = subprocess.Popen([sys.executable, '-I', temp / 'scripts/first-proof.py', temp / 'input.json', temp / 'out'], env=env)
            try:
                deadline = time.monotonic() + 40
                while not (temp / 'out/a-1.tex').exists() or 'an article' not in (temp / 'out/b.2.tex').read_text():
                    self.assertLess(time.monotonic(), deadline)
                    time.sleep(0.1)
                self.assertEqual((temp / 'out/a-1.tex').read_text(), driver.BLANK)
                words = (temp / 'w/work.args').read_text().split()
                key = Path(words[words.index('--api-key-file') + 1])
                self.assertEqual([p.stat().st_mode & 0o777 for p in (key, key.parent)], [0o600, 0o700])
                self.assertFalse(key.is_relative_to(temp / 'w'))
                for command in Path('/proc').glob('[0-9]*/cmdline'):
                    try:
                        text = command.read_text(errors='replace')
                    except OSError:
                        continue  # it ended
                    self.assertFalse(provider_key in text or key.read_text() in text, command)
                run.send_signal(signal.SIGTERM)
                self.assertEqual(run.wait(20), 0)
            finally:
                run.kill()
            self.assertIn('1/2 solutions written', json.loads((temp / 'out/progress.json').read_text())['status'])
            self.assertNotIn(provider_key, (temp / 'w/work.env').read_text())
            self.assertIn('\nONESHOT_JOBS=12\n', (temp / 'w/work.env').read_text())
            self.assertFalse(key.exists())


@unittest.skipUnless((ROOT / '.git').exists(), 'needs a Git checkout')
class ExportTest(unittest.TestCase):
    def test_the_submission_repository_has_all_that_its_build_copies(self):
        with tempfile.TemporaryDirectory() as folder:
            clone, out = Path(folder, 'clone'), Path(folder, 'submission')
            subprocess.run(['git', 'clone', '--quiet', '--shared', str(ROOT), str(clone)], check=True)
            command = [str(clone / 'scripts/first-proof-export.sh'), 'host/fp8', str(out)]
            self.assertIn('wrote', subprocess.run(command, capture_output=True, text=True, check=True).stdout)
            self.assertEqual({p.name for p in out.iterdir()}, {'Dockerfile', 'hardware.json', 'README.md', '.dockerignore', 'src'})
            allowed = [line[1:].strip('/') for line in (out / '.dockerignore').read_text().splitlines() if line.startswith('!')]
            copied = [source for line in (out / 'Dockerfile').read_text().splitlines() if line.startswith('COPY ') and '--from=' not in line
                      for source in line.split()[1:-1] if not source.startswith('--')]
            self.assertIn('src', copied)
            for source in [*copied, *allowed]:
                self.assertTrue((out / source).exists(), source)
                self.assertTrue(source == 'src' or any(source.startswith(root) for root in allowed), source)
            readme = (out / 'README.md').read_text()
            self.assertIn('`host/fp8`', readme)
            self.assertNotIn('`PROVIDER`', readme)
            self.assertIn('PROVIDER=host/fp8', (out / 'Dockerfile').read_text())
            self.assertTrue((out / 'src/docs/first-proof.md').exists() and '](src/docs/first-proof.md)' in readme)
            # Only a clean checkout is exported.
            (clone / 'README.md').write_text('')
            self.assertEqual(subprocess.run([*command[:2], f'{out}-2'], capture_output=True).returncode, 1)


if __name__ == '__main__':
    unittest.main()
