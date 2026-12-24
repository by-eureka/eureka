"""scripts/first-proof.py: the proxy that holds the provider's key, and the files that First Proof reads."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import importlib.util
import json
import os
from pathlib import Path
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
        if status != 200:
            self.send_response(status)
            self.send_header('Retry-After', '0')
            self.end_headers()
            self.wfile.write(b'no: ' + self.headers['Authorization'].encode())
            return
        self.send_response(200)
        self.send_header('Content-Type', 'text/event-stream')
        self.end_headers()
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
        self.upstream = driver.Upstream({'API_KEY': 'provider-key', 'BASE_URL': url, 'MODEL': 'real-model'}, self.log)
        proxy, self.url = serve(driver.handler(self.upstream, 'local-token'))
        for server in (provider, proxy):
            self.addCleanup(server.server_close)
            self.addCleanup(server.shutdown)

    def call(self, token='local-token'):
        request = urllib.request.Request(self.url + '/v1/chat/completions', json.dumps(
            {'model': 'alias', 'stream': True, 'messages': []}).encode(),
            {'Authorization': f'Bearer {token}', 'X-Step': 'samples/1/vote-0'})
        return urllib.request.urlopen(request, timeout=20).read().decode()

    def lines(self):
        return [json.loads(line) for line in self.log.read_text().splitlines()]

    def test_a_call_is_repeated_logged_and_sent_with_the_providers_key_and_model(self):
        Provider.replies = [429, 503]
        self.assertIn('[DONE]', self.call())
        self.assertEqual([key for key, _ in Provider.seen], ['Bearer provider-key'] * 3)
        self.assertEqual(Provider.seen[-1][1]['model'], 'real-model')
        self.assertTrue(Provider.seen[-1][1]['stream_options']['include_usage'])
        [line] = self.lines()
        self.assertEqual([line[k] for k in ('step', 'model', 'provider', 'status')],
                         ['samples/1/vote-0', 'm-1', 'HostA', 'ok'])
        self.assertEqual([line[k] for k in ('input_tokens', 'cached_tokens', 'output_tokens', 'reasoning_tokens')],
                         [70, 60, 9, 5])
        self.assertEqual(line['provider_usage'], USAGE)
        self.assertEqual((self.upstream.total['retries'], self.upstream.total['cost'], self.upstream.running), (2, 0.25, 0))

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

    def test_an_openrouter_call_names_one_host_and_no_fallback(self):
        upstream = driver.Upstream({'API_KEY': 'k', 'PROVIDER': 'deepinfra/fp8'}, self.log)
        body = json.loads(upstream.body({'stream': True}))
        self.assertEqual(body['provider'], {'order': ['deepinfra/fp8'], 'allow_fallbacks': False})


class DriverTest(unittest.TestCase):
    def test_every_problem_has_an_answer_from_the_start_and_after_a_stop(self):
        """A stand-in for firstproof-run.sh answers one problem. The stop comes while it still works."""
        with tempfile.TemporaryDirectory() as temp:
            temp = Path(temp)
            (temp / 'scripts').mkdir()
            (temp / 'examples').symlink_to(ROOT / 'examples')
            (temp / 'scripts/first-proof.py').write_text(SCRIPT.read_text())
            (temp / 'scripts/firstproof-run.sh').write_text(
                'env > "$WORK.env"; for a; do last=$a; done; mkdir -p "$last"; sleep 1\n'
                'echo "an article" > "$last/problem-02.tex"; exec sleep 60\n')
            (temp / 'input.json').write_text(json.dumps({'problems': [{'id': i, 'latex': 'Prove it.'} for i in ('a-1', 'b.2')]}))
            env = {**os.environ, 'API_KEY': 'provider-key', 'WORK_ROOT': str(temp / 'w'), 'BASE_URL': 'http://127.0.0.1:9'}
            run = subprocess.Popen([sys.executable, '-I', temp / 'scripts/first-proof.py', temp / 'input.json', temp / 'out'], env=env)
            try:
                deadline = time.monotonic() + 40
                while not (temp / 'out/a-1.tex').exists() or 'an article' not in (temp / 'out/b.2.tex').read_text():
                    self.assertLess(time.monotonic(), deadline)
                    time.sleep(0.1)
                self.assertEqual((temp / 'out/a-1.tex').read_text(), driver.BLANK)
                run.send_signal(signal.SIGTERM)
                self.assertEqual(run.wait(20), 0)
            finally:
                run.kill()
            self.assertIn('1/2 solutions written', json.loads((temp / 'out/progress.json').read_text())['status'])
            self.assertNotIn('provider-key', (temp / 'w/work.env').read_text())
            self.assertEqual((temp / 'w/key').stat().st_mode & 0o777, 0o600)


if __name__ == '__main__':
    unittest.main()
