"""Check the pod's startup and workspace operations without a cloud allocation."""
import base64
from contextlib import ExitStack
import importlib.util
from io import BytesIO
import json
import os
from pathlib import Path
import runpy
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock, patch


SCRIPT = Path(__file__).resolve().parents[1] / 'deploy/tapis/pod.py'
spec = importlib.util.spec_from_file_location('pod_worker', SCRIPT)
pod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pod)


class PodStartup(unittest.TestCase):
    def test_entrypoint_selects_serve_and_command_modes(self):
        with patch.object(sys, 'argv', [str(SCRIPT), 'serve']), patch('os.access', return_value=True):
            with self.assertRaisesRegex(RuntimeError, 'read-only'):
                runpy.run_path(str(SCRIPT), run_name='__main__')
        with patch.object(sys, 'argv', [str(SCRIPT), 'command']), patch.dict(os.environ, {}, clear=True):
            with self.assertRaisesRegex(KeyError, 'SSH_ORIGINAL_COMMAND'):
                runpy.run_path(str(SCRIPT), run_name='__main__')
        with patch.object(sys, 'argv', [str(SCRIPT), 'other']), self.assertRaises(SystemExit) as error:
            runpy.run_path(str(SCRIPT), run_name='__main__')
        self.assertEqual(error.exception.code, 2)

    def test_requires_a_read_only_controller_public_key(self):
        for present, writable in ((False, False), (True, True)):
            with self.subTest(present=present), patch('os.path.isfile', return_value=present), \
                 patch('os.access', return_value=writable), patch('subprocess.run') as keygen:
                with self.assertRaisesRegex(RuntimeError, 'read-only'):
                    pod.serve()
                keygen.assert_not_called()

    def test_launches_ssh_with_the_generated_host_key_and_configured_command(self):
        with patch('os.path.isfile', return_value=True), patch('os.access', return_value=False), \
             patch('os.umask') as umask, patch('subprocess.run') as keygen, patch('os.execv') as execute:
            pod.serve()
        umask.assert_called_once_with(0o077)
        keygen.assert_called_once_with(['ssh-keygen', '-q', '-t', 'ed25519', '-N', '', '-f', '/run/eureka/host'], check=True)
        executable, args = execute.call_args.args
        self.assertEqual(executable, '/usr/sbin/sshd')
        self.assertIn('AuthorizedKeysFile=/etc/ssh/eureka_authorized_keys', args)
        self.assertIn('HostKey=/run/eureka/host', args)
        self.assertIn('ForceCommand=/usr/local/bin/eureka-pod command', args)

    def test_network_policy_initialization_error_stops_startup_and_releases_context(self):
        for error, message in (('prctl', 'prctl'), ('init', 'seccomp_init'), ('resolve', 'unrecognized syscall'),
                               ('rule', 'failed to add'), ('load', 'failed to apply'), (None, None)):
            with self.subTest(stage=error):
                libc, seccomp = Mock(), Mock()
                libc.prctl.return_value = int(error == 'prctl')
                seccomp.seccomp_init.return_value = None if error == 'init' else 42
                seccomp.seccomp_syscall_resolve_name.return_value = -1 if error == 'resolve' else 1
                seccomp.seccomp_rule_add_array.return_value = int(error == 'rule')
                seccomp.seccomp_load.return_value = int(error == 'load')
                with ExitStack() as ctx:
                    ctx.enter_context(patch('ctypes.CDLL', side_effect=[libc, seccomp]))
                    if message:
                        ctx.enter_context(self.assertRaisesRegex((OSError, RuntimeError), message))
                    pod.restrict_network()
                if error in ('prctl', 'init'):
                    seccomp.seccomp_release.assert_not_called()
                else:
                    seccomp.seccomp_release.assert_called_once_with(42)


class PodWorkspace(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.work = Path(temp.name)
        override = patch.object(pod, 'WORK', self.work)
        override.start()
        self.addCleanup(override.stop)

    def test_reads_exact_bytes_and_enforces_both_transfer_limits(self):
        (self.work / 'src').mkdir()
        data = 'α\r\n'.encode()
        target = self.work / 'src/Proof.lean'
        target.write_bytes(data)
        output = BytesIO()
        with patch.object(sys, 'stdout', Mock(buffer=output)), patch.object(pod, 'MAX_FILE', len(data)):
            pod.file_op('read', 'src/Proof.lean')
        self.assertEqual(output.getvalue(), data)
        with patch.object(pod, 'MAX_FILE', len(data)-1):
            with self.assertRaisesRegex(ValueError, 'too large'):
                pod.file_op('read', 'src/Proof.lean')
            with patch.object(sys, 'stdin', Mock(buffer=BytesIO(data))), self.assertRaisesRegex(ValueError, 'too large'):
                pod.file_op('write', 'src/Proof.lean')
        self.assertEqual(target.read_bytes(), data)

    def test_invalid_paths_and_files_report_an_error_before_emitting_data(self):
        with self.assertRaisesRegex(ValueError, 'invalid workspace path'):
            pod.file_op('read', '')
        (self.work / 'moving.txt').write_text('before')
        with patch('os.fstat', side_effect=[Mock(st_mode=0o100600), Mock(st_size=6, st_ctime_ns=1),
                                           Mock(st_size=6, st_ctime_ns=2)]), self.assertRaisesRegex(RuntimeError, 'changed during capture'):
            pod.file_op('read', 'moving.txt')
        with patch('os.fstat', return_value=Mock(st_mode=0)), self.assertRaisesRegex(ValueError, 'regular file'):
            pod.file_op('read', 'moving.txt')

    @unittest.skipUnless(sys.platform.startswith('linux'), 'pod writes use Linux procfs')
    def test_write_renames_complete_contents_and_cleans_up_on_failure(self):
        target = self.work / 'Proof.lean'
        target.write_bytes(b'old')
        with patch.object(sys, 'stdin', Mock(buffer=BytesIO(b'new'))):
            pod.file_op('write', target.name)
        self.assertEqual(target.read_bytes(), b'new')
        with patch.object(sys, 'stdin', Mock(buffer=BytesIO(b'next'))), patch('os.replace', side_effect=OSError('failed write')):
            with self.assertRaisesRegex(OSError, 'failed write'):
                pod.file_op('write', target.name)
        self.assertEqual(target.read_bytes(), b'new')
        self.assertEqual(list(self.work.iterdir()), [target])

    def test_command_accepts_only_the_supported_argument_shapes(self):
        def invoke(args):
            command = base64.b64encode(json.dumps(args).encode()).decode()
            with patch.dict(os.environ, {'SSH_ORIGINAL_COMMAND': command}, clear=True), patch('os.chdir'), \
                 patch.object(pod, 'restrict_network'):
                pod.command()
        for args in ([], {}, [1]):
            with self.subTest(args=args), self.assertRaisesRegex(ValueError, 'argument list'):
                invoke(args)
        for args in (['unknown'], ['read'], ['exec']):
            with self.subTest(args=args), self.assertRaisesRegex(ValueError, 'unknown operation'):
                invoke(args)
        with patch.object(pod, 'file_op') as file_op:
            invoke(['read', 'Proof.lean'])
            file_op.assert_called_once_with('read', 'Proof.lean')
        with patch('subprocess.run') as tar:
            invoke(['stage'])
            tar.assert_called_once_with(['tar', '-xf', '-', '--no-same-owner', '--no-same-permissions'], check=True)
            self.assertEqual(os.readlink(self.work / '.lake/packages'), '/project/.lake/packages')
        with patch('os.execvp') as execute:
            invoke(['exec', 'lean', '--version'])
            execute.assert_called_once_with('lean', ['lean', '--version'])
