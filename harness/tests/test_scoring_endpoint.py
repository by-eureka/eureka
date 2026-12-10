"""Exercise the scoring CLI and its on-disk receipt against a loopback HTTP server."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
from threading import Thread
import unittest


SCRIPT = Path(__file__).resolve().parents[2] / 'scripts/score-logprobs.py'


class ScoringEndpoint(unittest.TestCase):
    def test_retries_a_misaligned_result_and_preserves_a_concurrent_writer(self):
        requests = []
        response_ids = [[10, 21], [10, 20], [10, 20]]
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            source, output = root / 'ids.json', root / 'result.json'
            source.write_text('[10,20]')

            class Provider(BaseHTTPRequestHandler):
                def log_message(self, *_):
                    pass

                def do_POST(self):
                    requests.append((self.path, self.headers.get('Authorization'),
                                     json.loads(self.rfile.read(int(self.headers['Content-Length'])))))
                    if len(requests) == 3:
                        output.write_bytes(b'concurrent writer')
                    ids = response_ids[len(requests)-1]
                    data = json.dumps({'choices': [{'prompt_token_ids': ids, 'prompt_logprobs': [
                        None, {str(ids[1]): {'logprob': -0.25, 'decoded_token': 'π'}}]}]}).encode()
                    self.send_response(200)
                    self.send_header('Content-Type', 'application/json')
                    self.send_header('Content-Length', str(len(data)))
                    self.end_headers()
                    self.wfile.write(data)

            server = ThreadingHTTPServer(('127.0.0.1', 0), Provider)
            thread = Thread(target=server.serve_forever)
            thread.start()
            try:
                url = f'http://127.0.0.1:{server.server_port}/v1'
                cmd = [sys.executable, str(SCRIPT), str(source), '--token-ids', '--output', str(output), '--base-url', url, '--model', 'fixture']
                env = {k: v for k, v in os.environ.items() if k not in ('API_KEY_FILE', 'OPENAI_API_KEY')}
                env.update(DEEPSEEK_API_KEY='test-only', NO_PROXY='127.0.0.1', no_proxy='127.0.0.1')
                def score():
                    return subprocess.run(cmd, env=env, capture_output=True, text=True, timeout=10)
                failed = score()
                self.assertNotEqual(failed.returncode, 0)
                self.assertIn('misaligned scores', failed.stderr)
                self.assertFalse(output.exists())
                result = score()
                self.assertEqual(result.returncode, 0, result.stderr)
                saved = json.loads(output.read_bytes())
                self.assertEqual(saved['endpoint'], url + '/completions')
                self.assertEqual(saved['request'], requests[-1][2])
                self.assertEqual(saved['tokens'][1], {'index': 1, 'token_id': 20, 'token': 'π', 'logprob': -0.25})
                self.assertNotIn(b'test-only', output.read_bytes())
                output.unlink()
                self.assertNotEqual(score().returncode, 0)
                self.assertEqual(output.read_bytes(), b'concurrent writer')
                self.assertCountEqual(root.iterdir(), [source, output])
                for endpoint, auth, body in requests:
                    self.assertEqual((endpoint, auth, body['prompt']), ('/v1/completions', 'Bearer test-only', [10,20]))
            finally:
                server.shutdown()
                thread.join()
                server.server_close()
