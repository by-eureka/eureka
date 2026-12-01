import { spawn, ChildProcess } from 'node:child_process';
import { openSync, closeSync } from 'node:fs';
import * as path from 'node:path';
import { buildInvocation, controllerEnv } from './invocation';

/** Start the controller directly, so SIGTERM reaches its save-and-cleanup handler. */
export function launchController(invocation: ReturnType<typeof buildInvocation>, directory: string, apiKey?: string): ChildProcess {
  const log = openSync(path.join(directory, 'run.log'), 'wx', 0o600);
  try {
    return spawn(invocation.executable, invocation.args, {
      cwd: invocation.cwd, env: controllerEnv(apiKey), stdio: ['ignore', log, log], shell: false,
    });
  } finally { closeSync(log); }
}
