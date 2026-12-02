"""Validate the image's toolchain and package revisions without a model call."""
import json
from pathlib import Path
import subprocess
import sys

request = json.load(sys.stdin)
toolchain = request.get('toolchain')
if toolchain:
    subprocess.run(['elan', 'run', toolchain.strip(), 'lean', '--githash'], check=True)
for package in request.get('packages', []):
    name = package.get('name')
    if not isinstance(name, str) or not name or name in ('.', '..') or '/' in name or '\\' in name:
        sys.exit('Invalid project package name')
    directory = Path('/opt/eureka/packages', name)
    if not directory.is_dir():
        sys.exit('Runtime image is missing package ' + name + '. Select the image matching this project.')
    if package.get('type') == 'git':
        revision = subprocess.check_output(['git', '-C', str(directory), 'rev-parse', 'HEAD'], text=True).strip()
        if revision != package.get('rev'):
            sys.exit('Runtime image has a different revision of ' + name)
print('Runtime toolchain and dependency pins match.')
