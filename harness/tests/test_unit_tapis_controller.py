"""Exercise the controller-facing Tapis request, startup receipt and command contracts."""
import base64
from contextlib import ExitStack, redirect_stderr, redirect_stdout
import importlib.util
from io import BytesIO, StringIO
import json
import os
from pathlib import Path
import runpy
import ssl
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock, patch
from urllib.error import HTTPError, URLError


SCRIPT = Path(__file__).resolve().parents[2] / 'scripts/tapis-pod.py'
spec = importlib.util.spec_from_file_location('pod_controller', SCRIPT)
pods = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pods)


class ProviderRequests(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.key = Path(temp.name) / 'token'
        self.key.write_text('fixture-token\n')
        env = patch.dict(os.environ, {'TAPIS_TOKEN_FILE':str(self.key)}, clear=True)
        env.start()
        self.addCleanup(env.stop)
        transport = patch('urllib.request.build_opener')
        self.opener = transport.start()
        self.addCleanup(transport.stop)
        self.send = self.opener.return_value.open

    def test_authenticated_requests_encode_payloads_and_do_not_follow_redirects(self):
        for method, payload in (('GET', None), ('POST', {'example':'é'})):
            self.send.return_value = BytesIO(b'{"status":"success","result":{"id":"fixture"}}')
            self.assertEqual(pods.request(method, '/demo', payload, 2), {'id':'fixture'})
            req, = self.send.call_args.args
            self.assertEqual(req.full_url, pods.API + '/demo')
            self.assertEqual(req.get_method(), method)
            self.assertEqual(req.get_header('X-tapis-token'), 'fixture-token')
            self.assertEqual(json.loads(req.data) if req.data else None, payload)
            self.assertEqual(self.send.call_args.kwargs, {'timeout':2})
            policy, = self.opener.call_args.args
            self.assertIsNone(policy.redirect_request(req, None, 302, 'redirect', {}, 'https://example.invalid'))

    def test_missing_credentials_stop_before_transport(self):
        self.key.write_text('  \n')
        with self.assertRaisesRegex(ValueError, 'empty Tapis token file'):
            pods.request('GET', '/demo', None, 2)
        os.environ.pop('TAPIS_TOKEN_FILE')
        with self.assertRaisesRegex(ValueError, 'set TAPIS_TOKEN_FILE'):
            pods.request('GET', '/demo', None, 2)
        self.send.assert_not_called()

    def test_known_http_and_transport_failures_have_distinct_outcomes(self):
        def error(code, content):
            return HTTPError(pods.API, code, 'fixture', {}, BytesIO(content))
        for method in ('GET','DELETE'):
            self.send.side_effect = error(404, b'')
            self.assertIsNone(pods.request(method, '/demo', None, 3))
        for exception, expected, message in (
            (error(503, b'{"message":"retry fixture-token"}'), pods.TransientError, 'retry \\[redacted\\]'),
            (error(409, b'invalid response'), pods.ConflictError, 'HTTP 409'),
            (error(403, b'{"message":"denied"}'), RuntimeError, 'HTTP 403'),
            (URLError(ssl.SSLCertVerificationError()), RuntimeError, 'certificate verification failed'),
            (TimeoutError(), pods.TransientError, 'TimeoutError'),
        ):
            with self.subTest(message=message):
                self.send.side_effect = exception
                with self.assertRaisesRegex(expected, message) as caught:
                    pods.request('POST', '/demo', {}, 3)
                self.assertNotIn('fixture-token', str(caught.exception))
        self.send.side_effect = None
        self.send.return_value = BytesIO(b'{"status":"error"}')
        with self.assertRaisesRegex(RuntimeError, 'POST /demo failed'):
            pods.request('POST','/demo', {}, 3)

    def test_deadline_limits_retries_and_empty_slots_are_rejected(self):
        with patch('time.monotonic', return_value=10), patch('time.sleep') as sleep, patch('random.uniform', return_value=8):
            pods.backoff(12, 10)
            sleep.assert_called_once_with(2)
            with self.assertRaisesRegex(TimeoutError, 'deadline'):
                pods.seconds_left(10)
        with patch.dict(os.environ, {'TAPIS_MAX_STARTING':'0'}), self.assertRaisesRegex(ValueError, 'positive'):
            with pods.startup_slot():
                self.fail('invalid capacity admitted an attempt')


class PodProvisioning(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.state = self.root / 'attempt'
        self.manifest = b'{"packages":[{"name":"mathlib","rev":"fixture"}]}'
        (self.root/'lake-manifest.json').write_bytes(self.manifest)
        (self.root/'lean-toolchain').write_text('fixture')
        self.now = 0
        self.delay = 10
        self.statuses = []
        self.keys = []
        self.probes = []
        self.manifest_reply = self.manifest
        self.staged = None
        self.cleanup = Mock()
        self.template = None
        self.hash = b'0' * 40
        self.ident = 'eur0000000000000042'

    def api(self, method, path, *args, **kwargs):
        if method == 'GET':
            status = self.statuses.pop(0) if self.statuses else 'AVAILABLE'
            return {'description':self.template['description'], 'status':status}
        self.assertEqual((path, args[0]), ('/'+self.ident+'/exec', pods.HOST_KEY))
        return self.keys.pop(0) if self.keys else {'execution_results':[{'stdout':'ssh-ed25519 YQ=='}]}

    def run_command(self, command, **options):
        if command[0] == 'ssh-keygen':
            (self.state/'identity.pub').write_text('ssh-ed25519 YQ== fixture')
        elif command[0] == 'tar':
            self.assertIn('--exclude=.lake', command)
            options['stdout'].write(b'template archive')
        else:
            operation = json.loads(base64.b64decode(command[-1]))
            if operation == ['stage']:
                self.staged = options['stdin'].read()
            elif operation[-1] == '--githash':
                if self.probes:
                    result = self.probes.pop(0)
                    if isinstance(result, Exception):
                        raise result
                    return result
                return subprocess.CompletedProcess(command, 0, stdout=self.hash)
            else:
                replies = {'/project/lake-manifest.json':self.manifest_reply, '--version':b'beam-version\n', '-m':b'aarch64\n'}
                return subprocess.CompletedProcess(command, 0, stdout=replies[operation[-1]])

    def start(self, *, replacement=None, allow=True, deadline=1000, image='debganguly/infinilean:fixture'):
        def submit(template, _deadline):
            self.template = template
        def wait(*_):
            self.now += self.delay
        with ExitStack() as ctx:
            for target, value in (('api',self.api), ('submit',submit), ('backoff',wait), ('delete',self.cleanup)):
                ctx.enter_context(patch.object(pods, target, value))
            ctx.enter_context(patch.object(pods, 'claim_certified_name', return_value=replacement))
            ctx.enter_context(patch('time.monotonic', side_effect=lambda:self.now))
            ctx.enter_context(patch('subprocess.run', side_effect=self.run_command))
            ctx.enter_context(patch('subprocess.check_output', return_value=self.hash))
            ctx.enter_context(patch.dict(os.environ, {'TAPIS_SCRATCH_MIB':'64'}, clear=True))
            ctx.enter_context(redirect_stdout(StringIO()))
            pods.create_once(self.state, self.root, image, 2048, 500, deadline, self.ident, allow_replacement=allow)

    def test_readiness_requires_a_key_compiler_packages_and_staged_sources(self):
        self.statuses = ['REQUESTED','REQUESTED']
        self.keys = [[], [{'stdout':'not ready'}]]
        self.probes = [subprocess.TimeoutExpired('ssh', 25), subprocess.CompletedProcess([], 255, stderr=b'not ready')]
        self.start()
        receipt = json.loads((self.state/'runtime.json').read_text())
        self.assertEqual({k:receipt[k] for k in ('pod_id','compiler','beam','architecture','status')},
                         dict(pod_id=self.ident, compiler=self.hash.decode(), beam='beam-version', architecture='aarch64', status='AVAILABLE'))
        self.assertEqual(self.staged, b'template archive')
        self.assertEqual(self.template['resources']['ephemeral_storage_limit'], 64)
        self.assertEqual((self.state/'known_hosts').read_text().strip(), self.ident+'.pods.tacc.tapis.io ssh-ed25519 YQ==')
        statuses = [r['status'] for r in map(json.loads,(self.state/'startup.jsonl').read_text().splitlines())]
        self.assertEqual(statuses, ['REQUESTED','AVAILABLE'])
        self.cleanup.assert_not_called()

    def test_package_mismatch_preserves_original_failure_if_cleanup_needs_attention(self):
        self.manifest_reply = b'{"packages":[]}'
        self.cleanup.side_effect = RuntimeError('retry cleanup')
        with redirect_stderr(StringIO()) as message, self.assertRaisesRegex(RuntimeError, 'dependencies differ'):
            self.start()
        self.assertIn('cleanup pending', message.getvalue())
        self.assertFalse((self.state/'runtime.json').exists())

    def test_terminal_state_deadline_and_unversioned_image(self):
        with self.assertRaisesRegex(ValueError, 'versioned'):
            self.start(image='debganguly/infinilean:latest')
        self.statuses = ['ERROR']
        with self.assertRaisesRegex(RuntimeError, 'stopped during startup'):
            self.start()
        self.cleanup.assert_called_once_with(self.state)
        self.state = self.root/'late'
        self.statuses = ['REQUESTED']
        with self.assertRaisesRegex(RuntimeError, 'exceeded startup deadline'):
            self.start(deadline=5)

    def test_unready_ingress_can_request_a_certified_replacement(self):
        self.delay = 100
        default = subprocess.CompletedProcess([], 255, stderr=b'TRAEFIK DEFAULT CERT self-signed certificate')
        self.probes = [default,default]
        with self.assertRaises(pods.IngressCertificateUnavailable) as failure:
            self.start(replacement='certified-replacement')
        self.assertEqual(failure.exception.replacement, 'certified-replacement')
        self.assertFalse((self.state/'runtime.json').exists())

    def test_replacement_disabled_allows_the_same_ingress_to_become_ready(self):
        default = subprocess.CompletedProcess([], 255, stderr=b'TRAEFIK DEFAULT CERT self-signed certificate')
        self.probes = [default, default]
        self.start(replacement='unused', allow=False)
        self.assertEqual(json.loads((self.state/'runtime.json').read_text())['pod_id'], self.ident)


class ControllerCommands(unittest.TestCase):
    def test_entrypoint_usage_and_create_delete_dispatch(self):
        with patch.object(sys,'argv',[str(SCRIPT),'--help']), patch('os.umask') as umask, \
             redirect_stdout(StringIO()) as help_text, self.assertRaises(SystemExit) as exit_status:
            runpy.run_path(str(SCRIPT), run_name='__main__')
        self.assertEqual(exit_status.exception.code, 0)
        self.assertIn('create,exec,read,write,delete', help_text.getvalue())
        umask.assert_called_once_with(0o077)
        with TemporaryDirectory() as tmp:
            state = Path(tmp).resolve() / 'attempt'
            with patch.object(sys,'argv',[str(SCRIPT),'create',str(state),'project','fixture-image','512','250']), \
                 patch.object(pods,'startup_slot') as slot, patch.object(pods,'create') as create:
                pods.main()
            slot.return_value.__enter__.assert_called_once()
            create.assert_called_once_with(state, Path('project'), 'fixture-image', 512, 250)
            with patch.object(sys,'argv',[str(SCRIPT),'delete',str(state)]), patch.object(pods,'delete') as delete:
                pods.main()
            delete.assert_called_once_with(state)

    def test_ssh_operations_forward_the_exact_arguments_and_only_transport_environment(self):
        with TemporaryDirectory() as tmp:
            state = Path(tmp)
            (state/'pod.json').write_text('{"id":"fixture"}')
            for args in (['read','Proofs/π.lean'], ['write','Proofs/π.lean'], ['exec','lean','file name.lean']):
                with self.subTest(args=args), patch.dict(os.environ, {'CONTROLLER_FIXTURE':'private value'}), \
                     patch.object(sys,'argv',[str(SCRIPT),args[0],str(state),*args[1:]]), patch('os.execvpe') as launch:
                    pods.main()
                binary, command, env = launch.call_args.args
                self.assertEqual(binary, 'ssh')
                self.assertEqual(json.loads(base64.b64decode(command[-1])), args)
                self.assertEqual(command[-2], 'prover@fixture.pods.tacc.tapis.io')
                self.assertEqual(env, {'HOME':str(Path.home()), 'LANG':'C.UTF-8', 'PATH':'/usr/bin:/bin'})

    def test_missing_cache_marker_and_unavailable_cache_do_not_undo_cleanup(self):
        with TemporaryDirectory() as tmp, patch.dict(os.environ, {'XDG_CACHE_HOME':tmp}):
            cache = pods.certified_names()
            (cache/'eur0000000000000001').touch()
            with patch.object(Path, 'unlink', side_effect=FileNotFoundError):
                self.assertIsNone(pods.claim_certified_name())
            state = Path(tmp)/'state'
            state.mkdir()
            (state/'pod.json').write_text('{"id":"eur0000000000000001", "description":"fixture"}')
            (state/'runtime.json').touch()
            (state/'identity').touch()
            with patch.object(pods,'api',return_value=None), patch.object(pods,'certified_names',side_effect=OSError('cache unavailable')), \
                 redirect_stderr(StringIO()) as message:
                pods.delete(state)
            self.assertTrue((state/'deleted').is_file())
            self.assertFalse((state/'identity').exists())
            self.assertIn('Could not cache', message.getvalue())
