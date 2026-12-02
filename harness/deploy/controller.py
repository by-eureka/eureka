"""Private stdin control channel. Credentials never enter Docker config/argv."""
import json
import os
import selectors
import signal
import subprocess
import sys
from urllib.parse import urlsplit, urlunsplit

stopping = False
def stop(*_):
    global stopping
    stopping = True
for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
    signal.signal(sig, stop)

request = json.loads(sys.stdin.buffer.readline())
env = os.environ.copy()
env['NO_PROXY'] = env['no_proxy'] = 'localhost,127.0.0.1,::1,[::1],host.docker.internal'
if request.get('key'):
    env['DEEPSEEK_API_KEY'] = request['key']
args = request['args']
if '--base-url' in args and os.environ.get('EUREKA_DOCKER_HOST_LOOPBACK') == '1':
    index = args.index('--base-url') + 1
    url = urlsplit(args[index])
    if url.hostname in ('localhost', '127.0.0.1', '::1'):
        args[index] = urlunsplit((url.scheme, 'host.docker.internal' + (':' + str(url.port) if url.port else ''), url.path, '', ''))
child = None
try:
    child = subprocess.Popen([request['executable'], *args], cwd=request['cwd'], env=env, stdin=subprocess.DEVNULL, start_new_session=True)
    with selectors.DefaultSelector() as selector:
        selector.register(sys.stdin, selectors.EVENT_READ)
        while child.poll() is None:
            if stopping or selector.select(timeout=.25):
                child.terminate()
                break
    code = child.wait()
finally:
    # Also covers startup failure or termination before Rust installs its signal
    # handler. Only containers belonging to this controller may be removed.
    owner = os.environ.get('EUREKA_DOCKER_OWNER')
    if owner:
        result = subprocess.run(['docker', 'ps', '-aq', '--filter', 'label=eureka.controller=' + owner], capture_output=True, text=True)
        ids = result.stdout.split()
        if ids:
            subprocess.run(['docker', 'rm', '-f', *ids], stdout=subprocess.DEVNULL)
sys.exit(code)
