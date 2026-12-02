import { spawn, ChildProcess } from 'node:child_process';
import { openSync, closeSync } from 'node:fs';
import * as path from 'node:path';
import { controllerArguments, dockerExecutable, DockerRuntime } from './docker';
import { buildInvocation, controllerEnv } from './invocation';

/** Start the controller directly, so SIGTERM reaches its save-and-cleanup handler. */
export function launchController(invocation: ReturnType<typeof buildInvocation>, directory: string, apiKey?: string, docker?: { storage: string; runtime: DockerRuntime }): ChildProcess {
  const log = openSync(path.join(directory, 'run.log'), 'wx', 0o600);
  try {
    if (docker) {
      const args = controllerArguments(docker.runtime, docker.storage, directory);
      const child = spawn(dockerExecutable(), args, { env: controllerEnv(undefined), stdio: ['pipe', log, log] });
      // Keep stdin open as the cancellation channel. A failed SSH connection may
      // close the pipe before this write; the child error/exit reports the failure.
      child.stdin!.on('error', () => {});
      const request = { ...invocation, args: [...invocation.args, '--docker-verifier', '--packages-volume', docker.runtime.volume], key: apiKey };
      const imageIndex = request.args.indexOf('--image');
      if (imageIndex >= 0) request.args[imageIndex + 1] = docker.runtime.image;
      child.stdin!.write(JSON.stringify(request) + '\n');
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
