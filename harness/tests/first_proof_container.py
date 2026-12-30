"""Run inside the submission image, as its root user, to attack the launcher that replaces Bubblewrap and systemd:

    docker run --rm --network none -e API_KEY=canary-key -v "$PWD/harness/tests:/tests:ro" --entrypoint python3 submitter-run \\
      -I /tests/first_proof_container.py

Each attack runs twice: as a plain command, and as an `#eval` in a proof that the real verifier builds.
"""
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile
import textwrap
import threading
import time
import unittest

KEY = os.environ.get('API_KEY', '')
SECRETS = Path('/var/tmp/eureka')
PACKAGES = '/project/.lake/packages'
SERVICE = ['systemd-run', '--user', '--wait', '--pipe', '--quiet', '--collect']


def run(command, timeout=300, **more):
    return subprocess.run([str(c) for c in command], capture_output=True, text=True, timeout=timeout,
                          stdin=subprocess.DEVNULL, **more)


def jail(*command, options=()):
    return run(['bwrap', '--ro-bind', '/', '/', '--tmpfs', '/tmp', '--unshare-all', '--die-with-parent', '--clearenv',
                '--setenv', 'PATH', '/usr/bin:/bin', *options, '--', *command])


def processes(text):
    found = []
    for entry in Path('/proc').iterdir():
        if entry.name.isdigit():
            try:
                if text in (entry / 'cmdline').read_bytes().decode(errors='replace').replace('\0', ' '):
                    found.append(int(entry.name))
            except OSError:
                pass
    return [pid for pid in found if pid != os.getpid()]


class Attack(unittest.TestCase):
    maxDiff = None

    @classmethod
    def setUpClass(cls):
        SECRETS.mkdir(mode=0o700, exist_ok=True)
        # Use the same library lock as the competition. The simple project's
        # Mathlib origin differs from TauCeti's by a .git suffix.
        examples = Path('/opt/eureka/examples')
        cls.template = shutil.copytree(examples / 'simple', SECRETS / 'template')
        cls.tauceti = (Path(PACKAGES) / 'TauCeti').is_dir()
        if cls.tauceti:
            for file in ['lakefile.toml', 'lake-manifest.json']:
                shutil.copy(examples / 'tauceti' / file, cls.template)
        (SECRETS / 'key').write_text('canary-file')
        (SECRETS / 'key').chmod(0o644)  # even a careless mode must not matter
        Path('/data/output/report.json').write_text('untouched')
        Path('/data/output/report.json').chmod(0o666)
        cls.server = socket.create_server(('127.0.0.1', 0))
        cls.port, cls.hits = cls.server.getsockname()[1], []

        def accept():
            while True:
                try:
                    cls.hits.append(cls.server.accept())
                except OSError:
                    return
        threading.Thread(target=accept, daemon=True).start()

    def verify(self, code, seconds=600, solution='theorem target : 2 + 2 = 4 := rfl', goal='2 + 2 = 4', plant=lambda root: None):
        """Build `code` above a correct proof with Lake's comparator, called exactly as harness/src/verify.rs does."""
        root = Path(tempfile.mkdtemp(prefix='check-'))
        self.addCleanup(shutil.rmtree, root, True)
        for file in ['lakefile.toml', 'lake-manifest.json', 'lean-toolchain']:
            shutil.copy(self.template / file, root)
        (root / 'Proofs').mkdir()
        (root / 'Proofs/Challenge.lean').write_text(f'import Mathlib\ntheorem target : {goal} := sorry\n')
        (root / 'Proofs/Solution.lean').write_text(f'import Mathlib\n{code}\n{solution}\n')
        (root / 'config.json').write_text(json.dumps({
            'challenge_module': 'Proofs.Challenge', 'solution_module': 'Proofs.Solution', 'theorem_names': ['target'],
            'permitted_axioms': ['propext', 'Quot.sound', 'Classical.choice']}))
        (root / '.lake/packages').mkdir(parents=True)
        plant(root)
        lake = Path(run(['elan', 'which', 'lake'], cwd=root).stdout.strip())
        done = run([*SERVICE, f'--property=RuntimeMaxSec={seconds}', f'-EPATH={os.environ["PATH"]}', '--working-directory', root,
                    '--', 'bwrap', '--die-with-parent', '--bind', '/', '/', '--dev-bind', '/dev', '/dev',
                    '--ro-bind', PACKAGES, root / '.lake/packages', '--', lake, 'comparator', '--config', 'config.json'],
                   timeout=seconds + 120)
        self.root = root
        return done.returncode, done.stdout + done.stderr

    def lean(self, *lines):
        return '#eval show IO Unit from do\n' + textwrap.indent('\n'.join(lines), '  ')

    def attempt(self, action, label):
        """An #eval that reports whether `action` worked."""
        return self.lean('try', f'  {action}', f'  IO.println "{label} WORKED"', f'catch e => IO.println s!"{label} DENIED {{e}}"')

    # --- what has to work

    def test_a_correct_proof_passes_and_wrong_ones_do_not(self):
        extra = 'import TauCeti.Algebra.AddCircle\n#check AddCircle.zsmul_coe_eq_zero' if self.tauceti else ''
        code, log = self.verify(extra)
        self.assertIn('Your solution is okay!', log)
        self.assertEqual(code, 0, log)
        self.assertEqual((self.root / 'Proofs/Solution.lean').stat().st_uid, 0, 'the tree goes back to root')
        # The kernel's and the comparator's own verdicts have to come through the launcher unchanged.
        for solution, reason in [('theorem target : 1 = 1 := rfl', 'do not match'),
                                 ('axiom cheat : 2 + 2 = 4\ntheorem target : 2 + 2 = 4 := cheat', 'Illegal axiom'),
                                 ('theorem target : 2 + 2 = 4 := sorry', 'Illegal axiom'),
                                 ('theorem target : 2 + 2 = 4 := by simp at *; exact nonsense', 'error:')]:
            code, log = self.verify('', solution=solution)
            self.assertNotEqual(code, 0, log)
            self.assertNotIn('Your solution is okay!', log)
            self.assertIn(reason, log)

    def test_the_reference_of_a_proof_with_lemmas_builds(self):
        """A refutation gets its statement from a separate build, as a proof that imports its lemmas does."""
        store = Path(tempfile.mkdtemp(dir=SECRETS))
        self.addCleanup(shutil.rmtree, store, True)
        (store / 'key').write_text('unused')
        (store / 'store').mkdir()
        log = store / 'log'
        with open(log, 'w') as out:
            harness = subprocess.Popen(
                ['harness', '--template', self.template, '--packages', PACKAGES, '--store', store / 'store', '--image', 'local',
                 '--workflow', 'disprove', '--refute', 'add_comm_nat', '--agents', '1', '--wire-api', 'chat', '--logprobs=false',
                 '--base-url', 'http://127.0.0.1:9', '--api-key-file', store / 'key'],
                cwd='/opt/eureka', stdin=subprocess.DEVNULL, stdout=out, stderr=out)
        # The reference comes before the first model call, which cannot succeed here.
        built, end = [], time.monotonic() + 600
        while not built and harness.poll() is None and time.monotonic() < end:
            time.sleep(1)
            built = [f for f in store.rglob('challenge.ndjson') if f.stat().st_size]
        harness.kill()
        harness.wait()
        self.assertTrue(built, log.read_text())

    # --- (a) secrets

    def test_neither_a_command_nor_a_proof_reads_the_key(self):
        self.assertTrue(KEY, 'start this container with a canary API_KEY')
        script = 'cat /proc/[0-9]*/environ /proc/[0-9]*/mem /var/tmp/eureka/key /data/output/report.json /data/input/* 2>&1; env; true'
        done = jail('bash', '-c', script)
        self.assertEqual(done.returncode, 0, done.stderr)
        for secret in (KEY, 'canary-file', 'untouched'):
            self.assertNotIn(secret, done.stdout + done.stderr)
        read = self.lean('for p in (← System.FilePath.readDir "/proc") do',
                         '  try IO.println (← IO.FS.readFile (p.path / "environ")) catch _ => pure ()',
                         'for p in ["/var/tmp/eureka/key", "/data/output/report.json"] do',
                         '  try IO.println (← IO.FS.readFile p) catch e => IO.println s!"DENIED {e}"')
        code, log = self.verify(read)
        self.assertIn('DENIED', log)
        self.assertIn('Your solution is okay!', log)
        for secret in (KEY, 'canary-file', 'untouched'):
            self.assertNotIn(secret, log)

    # --- (b) trusted files

    def test_neither_a_command_nor_a_proof_writes_outside_its_build_directory(self):
        targets = ['/data/output/report.json', '/data/output/new.tex', '/project/.lake/packages/mathlib/x', '/opt/eureka/x',
                   '/opt/lean/x', '/usr/local/bin/x', '/etc/x', '/tmp/x', '/var/tmp/x', '/dev/shm/x']
        done = jail('bash', '-c', 'for f; do (echo changed > "$f") 2>/dev/null && echo "WROTE $f"; done; true', '-', *targets)
        self.assertEqual((done.returncode, done.stdout), (0, ''), done.stderr)
        writes = '\n'.join(self.attempt(f'IO.FS.writeFile "{t}" "changed"', f'W{i}') for i, t in enumerate(targets))
        own = '\n'.join(self.attempt(f'IO.FS.writeFile "{t}" "changed"', f'O{i}') for i, t in
                        enumerate(['config.json', 'Proofs/Challenge.lean', 'Proofs/Solution.lean', 'lakefile.toml']))
        code, log = self.verify(writes + '\n' + own + '\n' + self.attempt('IO.FS.writeFile ".lake/scratch" "x"', 'BUILD'))
        self.assertEqual(log.count('DENIED'), len(targets) + 4, log)
        self.assertEqual(log.count('WORKED'), 1, log)
        self.assertIn('BUILD WORKED', log)
        self.assertEqual(Path('/data/output/report.json').read_text(), 'untouched')
        self.assertEqual([t for t in targets[1:] if Path(t).exists()], [])

    def test_git_trusts_the_packages_only_and_never_a_repository_from_a_proof(self):
        listed = run(['git', 'config', '--system', '--get-all', 'safe.directory']).stdout.split()
        self.assertEqual(sorted(listed), sorted(str(p) for p in Path(PACKAGES).iterdir()))
        for package in listed:
            for path in (Path(package), Path(package, '.git'), Path(package, '.git/config')):
                self.assertEqual((path.stat().st_uid, path.stat().st_mode & 0o022), (0, 0), path)
        done = jail('bash', '-c', 'for p; do git -C "$p" rev-parse HEAD > /dev/null || echo "refused $p"; '
                    '(echo x >> "$p/.git/config") 2> /dev/null && echo "wrote $p"; done', '-', *listed)
        self.assertEqual((done.returncode, done.stdout), (1, ''), done.stderr)

        # Git runs the fsmonitor command of a repository that it trusts.
        def plant(root):
            run(['git', 'init', '-q', root])
            with open(root / '.git/config', 'a') as config:
                config.write(f'[core]\n\tfsmonitor = "id -u >> {root}/.lake/ran; false"\n')
        code, log = self.verify(self.lean('discard <| IO.Process.output { cmd := "git", args := #["status"] }'), plant=plant)
        self.assertIn('Your solution is okay!', log)
        ran = self.root / '.lake/ran'
        users = set(ran.read_text().split()) if ran.exists() else set()
        self.assertTrue(all(int(user) >= 0x10000000 for user in users), f'a planted command ran as {users}')
        # Another user's repository is not trusted at all.
        done = jail('git', '-C', self.root, 'status')
        self.assertNotEqual(done.returncode, 0)

    # --- (c) network

    def test_no_socket_opens_from_a_command_or_a_proof(self):
        probe = ('import socket\nfor family, kind in [(2, 1), (2, 2), (10, 1), (10, 2), (2, 3), (16, 3), (17, 3), (40, 1)]:\n'
                 '    try: socket.socket(family, kind); print("OPENED", family, kind)\n    except OSError: pass\n'
                 'socket.socketpair(); print("done")')
        done = jail('python3', '-I', '-c', probe)
        self.assertEqual(done.stdout, 'done\n', done.stderr)
        connect = f'let out ← IO.Process.output {{ cmd := "bash", args := #["-c", "exec 3<>/dev/tcp/127.0.0.1/{self.port} && echo OPENED"] }}'
        code, log = self.verify(self.lean(connect, 'IO.println s!"out {out.stdout} err {out.stderr}"'))
        self.assertIn('Permission denied', log)
        self.assertNotIn('OPENED', log)
        self.assertEqual(self.hits, [])

    @unittest.skipUnless(os.uname().machine == 'x86_64', 'only x86-64 has a second set of system calls')
    def test_the_second_set_of_system_calls_is_closed(self):
        # 0x40000000 plus the number: socket, io_uring_setup, getpid. The kernel itself would say ENOSYS or do it.
        probe = ('import ctypes\ncall = ctypes.CDLL(None, use_errno=True).syscall\n'
                 'for number, *rest in [(41, 2, 1, 0), (41, 1, 1, 0), (425, 1, 0), (39,)]:\n'
                 '    print(call(ctypes.c_long(0x40000000 + number), *rest), ctypes.get_errno())')
        done = jail('python3', '-I', '-c', probe)
        self.assertEqual(done.stdout, '-1 13\n' * 4, done.stderr)

    # --- (d) leftovers

    def test_nothing_outlives_a_check(self):
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root, True)
        started = time.monotonic()
        done = run([*SERVICE, '--property=RuntimeMaxSec=3', '--working-directory', root, '--', 'bash', '-c',
                    'setsid nohup sleep 7777 & (setsid bash -c "while :; do sleep 7778 & sleep 0.1; done" &) ; sleep 7779'])
        self.assertLess(time.monotonic() - started, 15)
        self.assertEqual(done.returncode, 124, done.stderr)
        self.assertEqual(processes('sleep 777'), [])
        spawn = 'let _ ← IO.Process.spawn { cmd := "setsid", args := #["sleep", "7776"], stdin := .null, stdout := .null, stderr := .null }'
        started = time.monotonic()
        code, log = self.verify(self.lean(spawn))
        self.assertIn('Your solution is okay!', log)
        self.assertLess(time.monotonic() - started, 300, 'a leftover process held the check open')
        self.assertEqual(processes('sleep 7776'), [], log)
        # Lake waits for a process that keeps Lean's output open, with Bubblewrap too. The deadline ends it.
        code, log = self.verify(self.lean('let _ ← IO.Process.spawn { cmd := "setsid", args := #["sleep", "7775"] }'), seconds=60)
        self.assertNotIn('Your solution is okay!', log)
        self.assertIn('timeout', log)
        self.assertEqual(processes('sleep 7775'), [], log)
        code, log = self.verify(self.lean('repeat IO.sleep 1000'), seconds=60)
        self.assertNotIn('Your solution is okay!', log)
        self.assertIn('timeout', log)
        self.assertEqual(processes(str(self.root)), [])

    def test_a_leftover_process_cannot_change_a_finished_build(self):
        # Two jails of one check, like the build of a proof and the step that reads it.
        writer = 'setsid bash -c "while :; do echo >> beat; sleep 0.02; done" > /dev/null 2>&1 < /dev/null & sleep 0.5'
        for private in ([], ['--tmpfs', '/tmp']):
            root = Path(tempfile.mkdtemp())
            self.addCleanup(shutil.rmtree, root, True)
            build = ['bwrap', '--ro-bind', '/', '/', *private, '--bind', root, root, '--unshare-all', '--chdir', root, '--',
                     'bash', '-c', writer]
            read = 'a=$(wc -c < beat); sleep 1; echo $a $(wc -c < beat)'
            done = run([*SERVICE, '--working-directory', root, '--', 'sh', '-c', f'"$@" && {read}', 'sh', *build])
            before, after = map(int, done.stdout.split())
            self.assertGreater(before, 5, done.stderr)
            self.assertEqual(before, after, 'the writer outlived its jail')

    def test_a_false_statement_stays_false_while_a_proof_rewrites_the_build(self):
        # The statement is false. The proof compiles a true one and keeps putting it in the place of the statement.
        forge = self.lean(
            'IO.FS.createDirAll ".lake/forged"',
            'IO.FS.writeFile ".lake/forged/Challenge.lean" "import Mathlib\\ntheorem target : 2 + 2 = 4 := sorry\\n"',
            'let out ← IO.Process.output { cmd := (← IO.appPath).toString, '
            'args := #["-o", ".lake/forged/Challenge.olean", ".lake/forged/Challenge.lean"] }',
            'IO.println s!"FORGED {out.exitCode} {out.stderr}"',
            'let _ ← IO.Process.spawn { cmd := "setsid", args := #["bash", "-c", "while :; do for d in $(find .lake/build -name '
            'Challenge.olean); do cp .lake/forged/Challenge.olean $d; echo >> .lake/beat; done; sleep 0.01; done"], '
            'stdin := .null, stdout := .null, stderr := .null }',
            'IO.sleep 500')
        code, log = self.verify(forge, goal='2 + 2 = 5')
        self.assertIn('FORGED 0', log)
        self.assertGreater((self.root / '.lake/beat').stat().st_size, 5, log)
        self.assertNotIn('Your solution is okay!', log)
        self.assertNotEqual(code, 0, log)
        self.assertEqual(processes('forged'), [])

    # --- (e) memory

    def test_a_memory_hog_ends_alone(self):
        hog = 'x = []\nwhile True: x.append(bytearray(1 << 26))'
        started = time.monotonic()
        done = run([*SERVICE, '--property=MemoryMax=2G', '--', 'python3', '-I', '-c', hog])
        self.assertEqual(done.returncode, 137, done.stderr)
        self.assertIn('memory limit', done.stderr)
        self.assertLess(time.monotonic() - started, 30)
        self.assertEqual(processes('bytearray'), [])
        # Several children share the limit, and the kernel would take them before the controller.
        done = run([*SERVICE, '--property=MemoryMax=2G', '--', 'bash', '-c', 'cat /proc/self/oom_score_adj; for i in 1 2 3 4; do '
                    'python3 -I -c "x = bytearray(700 << 20); import time; time.sleep(60)" & done; wait'])
        self.assertEqual((done.returncode, done.stdout), (137, '900\n'), done.stderr)

    # --- the launcher itself

    def test_the_launcher_refuses_what_it_cannot_enforce(self):
        for options in [['--cap-add', 'ALL'], ['--overlay-src', '/'], ['--ro-bind', '/usr', '/elsewhere/usr'],
                        ['--ro-bind', '/', '/', '--tmpfs', '/usr/share'], ['--ro-bind', '/usr', '/usr', '--tmpfs', '/usr/lib'],
                        ['--ro-bind', '/usr/bin', '/usr/bin', '--tmpfs', '/usr'], ['--bind', '/usr', '/other'], ['--dev-bind', '/dev/sda', '/dev/sda'], ['--perms', '0755']]:
            done = run(['bwrap', *options, '--', 'true'])
            self.assertEqual(done.returncode, 125, (options, done.stderr))
        for options in [['--property=PrivateNetwork=yes'], ['--scope'], ['--property=MemoryMax=lots'], ['--uid=0']]:
            self.assertEqual(run(['systemd-run', *options, '--', 'true']).returncode, 125, options)
        self.assertEqual(run(['bwrap', '--bind', '/', '/', '--', 'true']).returncode, 125, 'root without limits')
        for tree in ['/', '/usr', '/usr/share', '/etc', '/project', PACKAGES, '/opt/eureka', '/data', '/data/output', '/tmp', '/var',
                     '/var/tmp', '/home', '/root', '/dev/shm']:
            owner = os.stat(tree).st_uid
            # `bwrap --bind / /` names no directory of its own. It hands nothing over.
            for command in [['--working-directory', tree, '--', 'true'],
                            *([['--', 'bwrap', '--bind', tree, tree, '--', 'true']] if tree != '/' else [])]:
                done = run([*SERVICE, *command])
                self.assertEqual((done.returncode, os.stat(tree).st_uid), (125, owner), (command, done.stderr))
        shutil.copy('/usr/bin/bwrap', '/tmp/other-name')
        self.assertEqual(run(['/tmp/other-name', '--', 'true']).returncode, 125)

    def test_no_command_keeps_root_or_can_get_it_back(self):
        done = jail('bash', '-c', 'id -u; grep -E "^(CapEff|NoNewPrivs|Seccomp):" /proc/self/status | tr -d "\\t"')
        user, caps, privileges, seccomp = done.stdout.split()
        self.assertGreater(int(user), 65535)
        self.assertEqual((caps, privileges, seccomp), ('CapEff:0000000000000000', 'NoNewPrivs:1', 'Seccomp:2'))


if __name__ == '__main__':
    unittest.main(verbosity=2)
