import { createHash } from 'node:crypto';
import { existsSync, readFileSync } from 'node:fs';
import * as path from 'node:path';

export function macInstance(storage: string) {
  return 'eureka-' + createHash('sha256').update(storage).digest('hex').slice(0, 10);
}

export function limaExecutable() {
  // VS Code launched from Finder may not inherit Homebrew's PATH.
  return ['/opt/homebrew/bin/limactl', '/usr/local/bin/limactl'].find(p => existsSync(p)) ?? 'limactl';
}

export function guestCommand(storage: string, ...args: string[]) {
  return ['shell', '--workdir=/', macInstance(storage), '--', ...args];
}

export function guestScript(name: 'controller' | 'preflight') {
  return readFileSync(path.join(__dirname, '../../scripts', `macos-${name}.py`), 'utf8');
}
