import { execFile, spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import { promisify } from 'node:util';
import { randomUUID } from 'node:crypto';
import { controllerEnv } from './invocation';
import { readBeneath } from './paths';

const exec = promisify(execFile);
export interface DockerRuntime { image: string; volume: string; socket: string; socketGid: number; hostNetwork?: boolean }
export function dockerExecutable() {
  return ['/Applications/Docker.app/Contents/Resources/bin/docker', '/usr/local/bin/docker', '/usr/bin/docker'].find(existsSync) ?? 'docker';
}
export function useDocker(backend: string, platform = process.platform) { return backend === 'docker' || (backend === 'auto' && platform === 'darwin'); }
export function bindMount(source: string, target = source, readonly = false) {
  if (![source, target].every(p => path.isAbsolute(p) && !/[,\r\n\0]/.test(p))) throw new Error('Docker runtime paths must be absolute and cannot contain commas or control characters.');
  return `type=bind,source=${source},target=${target}${readonly ? ',readonly' : ''}`;
}
export function containerName(directory: string) {
  const id = path.basename(directory);
  if (!/^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/.test(id)) throw new Error('Invalid run identifier.');
  return 'eureka-controller-' + id;
}
export async function dockerCommand(args: string[], timeout = 30000) {
  return exec(dockerExecutable(), args, { env: controllerEnv(undefined), timeout, maxBuffer: 4 * 1024 * 1024 });
}
export async function dockerAvailable() {
  try {
    const info = JSON.parse((await dockerCommand(['info', '--format', '{{json .}}'])).stdout);
    if (info.OSType !== 'linux') throw new Error('Select a Docker engine running Linux containers.');
  } catch (e) { throw new Error('Start Docker Desktop, then retry Eureka setup. ' + (e as Error).message); }
}
export async function prepareDockerRuntime(image: string, root?: string): Promise<DockerRuntime> {
  await dockerAvailable();
  const inspected = JSON.parse((await dockerCommand(['image', 'inspect', '--', image])).stdout)[0];
  if (inspected.Config?.Labels?.['io.eureka.runtime'] !== '1' || !/^sha256:[a-f0-9]{64}$/.test(inspected.Id)) throw new Error('Choose an Eureka Docker runtime image built with the controller and independent verifier.');
  const context = JSON.parse((await dockerCommand(['context', 'inspect'])).stdout)[0];
  const address = process.env.DOCKER_CONTEXT ? context.Endpoints?.docker?.Host : process.env.DOCKER_HOST || context.Endpoints?.docker?.Host;
  if (typeof address !== 'string' || !address.startsWith('unix://')) throw new Error('This backend requires a local Docker engine with a Unix socket. Use Remote SSH for a remote Linux host.');
  const localSocket = await fs.realpath(address.slice(7)), stat = await fs.stat(localSocket);
  if (!stat.isSocket()) throw new Error('Docker endpoint is not a Unix socket.');
  const volume = 'eureka-packages-' + inspected.Id.slice(7);
  await dockerCommand(['volume', 'create', '--label', 'io.eureka.runtime=' + inspected.Id, volume]);
  const stored = JSON.parse((await dockerCommand(['volume', 'inspect', volume])).stdout)[0];
  if (stored.Labels?.['io.eureka.runtime'] !== inspected.Id) throw new Error('Runtime package volume belongs to another image.');
  const manifest = root ? JSON.parse((await readBeneath(root, 'lake-manifest.json', 4 * 1024 * 1024)).toString()) : { packages: [] };
  if (!Array.isArray(manifest.packages)) throw new Error('lake-manifest.json needs a packages array.');
  const toolchain = root ? (await readBeneath(root, 'lean-toolchain', 4096)).toString().trim() : undefined;
  // Docker initializes a fresh volume from this image's immutable package tree.
  await jsonCommand(['run', '--rm', '-i', '--network', 'none', '--read-only', '--cap-drop', 'ALL', '--security-opt', 'no-new-privileges',
    '--mount', `type=volume,source=${volume},target=/opt/eureka/packages,readonly`, '--entrypoint', 'python3', inspected.Id,
    '-I', '/opt/eureka/preflight.py'], { toolchain, packages: manifest.packages });
  // Desktop's Mac-facing socket is a proxy and cannot be bind-mounted into
  // Linux. The Docker daemon resolves this source inside its own VM.
  const desktop = (await dockerCommand(['info', '--format', '{{.OperatingSystem}}'])).stdout.includes('Docker Desktop');
  return { image: inspected.Id, volume, socket: desktop ? '/var/run/docker.sock' : localSocket, socketGid: desktop ? 0 : stat.gid, hostNetwork: !desktop && process.platform === 'linux' };
}
async function jsonCommand(args: string[], request: unknown, keepOpen = false) {
  await new Promise<void>((resolve, reject) => {
    const child = spawn(dockerExecutable(), args, { env: controllerEnv(undefined), stdio: ['pipe', 'pipe', 'pipe'] });
    let output = ''; const collect = (data: Buffer) => { output = (output + data.toString()).slice(-16000); };
    child.stdout.on('data', collect); child.stderr.on('data', collect);
    const timer = setTimeout(() => { child.kill('SIGTERM'); reject(new Error('Docker runtime check timed out.')); }, 120000);
    child.stdin.on('error', () => {});
    child.on('error', reject); child.on('close', code => { clearTimeout(timer); code === 0 ? resolve() : reject(new Error(output || `Docker runtime check failed (exit ${code}).`)); });
    if (keepOpen) child.stdin.write(JSON.stringify(request) + '\n');
    else child.stdin.end(JSON.stringify(request));
  });
}
export function controllerArguments(runtime: DockerRuntime, storage: string, directory: string) {
  if (!process.getuid?.()) throw new Error('Run the Eureka Docker backend as your normal user, not root.');
  return ['run', '--rm', '-i', '--init', '--name', containerName(directory), '--label', 'io.eureka.role=controller',
    '--read-only', '--cap-drop', 'ALL', '--security-opt', 'no-new-privileges', '--tmpfs', '/tmp:rw,size=2g',
    '--user', `${process.getuid!()}:${process.getgid!()}`, '--group-add', String(runtime.socketGid), '--group-add', '0',
    '--mount', bindMount(path.join(storage, 'runs')), '--mount', bindMount(runtime.socket, '/var/run/docker.sock'),
    '--mount', `type=volume,source=${runtime.volume},target=/opt/eureka/packages,readonly,volume-nocopy`,
    ...(runtime.hostNetwork ? ['--network', 'host'] : ['--add-host', 'host.docker.internal:host-gateway', '-e', 'EUREKA_DOCKER_HOST_LOOPBACK=1']),
    '-e', 'DOCKER_HOST=unix:///var/run/docker.sock',
    '-e', 'EUREKA_DOCKER_OWNER=' + path.basename(directory), runtime.image];
}
export async function ensureDockerRunStopped(directory: string) {
  const name = containerName(directory);
  await dockerAvailable();
  for (const filter of [`name=^/${name}$`, `label=eureka.controller=${path.basename(directory)}`]) {
    if ((await dockerCommand(['ps', '-aq', '--filter', filter])).stdout.trim()) throw new Error('This Docker run still has a controller or worker container. Stop it and wait for cleanup before deleting its files.');
  }
}
export async function verifyDockerRuntime(runtime: DockerRuntime, storage: string) {
  const directory = path.join(storage, 'runs', randomUUID());
  await fs.mkdir(path.join(directory, 'store'), { recursive: true, mode: 0o700 });
  const candidate = path.join(directory, 'setup-candidate.lean');
  await fs.writeFile(candidate, 'theorem add_comm_nat (a b : Nat) : a + b = b + a := Nat.add_comm a b\n\ntheorem two_mul_eq (n : Nat) : 2 * n = n + n := Nat.two_mul n\n', { mode: 0o600 });
  try {
    await jsonCommand(controllerArguments(runtime, storage, directory), { executable: '/opt/eureka/harness/target/debug/harness', cwd: '/opt/eureka',
      args: ['--template', '/opt/eureka/selftest', '--store', path.join(directory, 'store'), '--packages', '/opt/eureka/packages',
        '--image', runtime.image, '--docker-verifier', '--packages-volume', runtime.volume, '--verify-only', candidate, '--memory-mib', '2048', '--cpus', '1'] }, true);
  } finally {
    // Never remove artifacts if Docker cannot confirm that all work stopped.
    await ensureDockerRunStopped(directory);
    await fs.rm(directory, { recursive: true, force: true });
  }
}
