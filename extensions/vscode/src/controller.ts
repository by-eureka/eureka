import { spawn, ChildProcess } from 'node:child_process';
import { openSync, closeSync } from 'node:fs';
import * as path from 'node:path';
import { guestCommand, guestScript, limaExecutable } from './macos';
import { buildInvocation, controllerEnv } from './invocation';

/** Start the controller directly, so SIGTERM reaches its save-and-cleanup handler. */
export function launchController(invocation: ReturnType<typeof buildInvocation>, directory: string, apiKey?: string, macStorage?: string): ChildProcess {
  const log = openSync(path.join(directory, 'run.log'), 'wx', 0o600);
  try {
    if (macStorage) {
      const args = guestCommand(macStorage, 'python3', '-I', '-u', '-c', guestScript('controller'));
      const child = spawn(limaExecutable(), args, { env: controllerEnv(undefined), stdio: ['pipe', log, log] });
      // Keep stdin open as the cancellation channel. A failed SSH connection may
      // close the pipe before this write; the child error/exit reports the failure.
      child.stdin!.on('error', () => {});
      child.stdin!.write(JSON.stringify({ ...invocation, key: apiKey }) + '\n');
      return child;
    }
    return spawn(invocation.executable, invocation.args, {
      cwd: invocation.cwd, env: controllerEnv(apiKey), stdio: ['ignore', log, log], shell: false,
    });
  } finally { closeSync(log); }
}

export function stopController(child: ChildProcess) {
  if (child.stdin) child.stdin.end();
  else child.kill('SIGTERM');
}
