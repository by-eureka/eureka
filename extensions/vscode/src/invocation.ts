import * as path from 'node:path';
import { Workflow } from './workflows';
export interface RunSettings {
  harnessPath: string; packagesPath: string; image: string; baseUrl: string; model: string;
  noBearerAuth: boolean; logprobs: boolean; maxTurns: number; maxOutputTokens: number;
  agents: number; memoryMiB: number; cpus: number; effort: string;
}
export function endpoint(value: string): string {
  const url = new URL(value);
  if (!['https:', 'http:'].includes(url.protocol) || url.username || url.password || url.search || url.hash) throw new Error('Use an HTTP(S) API base without credentials, query parameters or a fragment.');
  if (url.protocol === 'http:' && !['localhost', '127.0.0.1', '[::1]'].includes(url.hostname)) throw new Error('Remote model endpoints must use HTTPS. HTTP is supported only for a loopback model server.');
  if (/\/(responses|messages|chat\/completions)\/?$/.test(url.pathname)) throw new Error('Enter the API base, without /responses, /messages or /chat/completions.');
  return url.toString().replace(/\/$/, '');
}
export function keyId(baseUrl: string): string { return `eureka.apiKey:${endpoint(baseUrl)}`; }
export function buildInvocation(settings: RunSettings, runDir: string, workflow: Workflow, prompt: string, refute?: string) {
  const baseUrl = endpoint(settings.baseUrl);
  if (!settings.harnessPath || !settings.model.trim() || !settings.image.trim()) throw new Error('Configure the harness path, model and runtime image.');
  if (!Number.isSafeInteger(settings.maxTurns) || settings.maxTurns < 0) throw new Error('Invalid maxTurns; use 0 for unlimited or a positive integer.');
  if (settings.maxOutputTokens > 4294967295) throw new Error('maxOutputTokens exceeds the harness limit.');
  for (const [name, value] of Object.entries({ maxOutputTokens: settings.maxOutputTokens, agents: settings.agents, memoryMiB: settings.memoryMiB, cpus: settings.cpus })) {
    if (!Number.isFinite(value) || value <= 0 || (name !== 'cpus' && !Number.isInteger(value))) throw new Error(`Invalid ${name}.`);
  }
  if (!['low', 'high', 'max'].includes(settings.effort)) throw new Error('Invalid reasoning effort.');
  if (refute && workflow !== 'disprove') throw new Error('A refutation target requires the disprove workflow.');
  return {
    executable: path.join(settings.harnessPath, 'harness/target/debug/harness'), cwd: settings.harnessPath,
    args: [
      '--template', path.join(runDir, 'template'), '--store', path.join(runDir, 'store'),
      '--packages', settings.packagesPath || path.join(settings.harnessPath, 'lean-packages-dev'),
      '--beam-skill', path.join(settings.harnessPath, 'lean-beam/skills/lean-beam'),
      '--image', settings.image, '--network', 'none', '--base-url', baseUrl, '--model', settings.model,
      '--workflow', workflow, '--prompt', prompt, '--trace', path.join(runDir, 'trace.jsonl'),
      ...(settings.maxTurns === 0 ? ['--unlimited-turns'] : ['--max-turns', String(settings.maxTurns)]),
      '--max-output-tokens', String(settings.maxOutputTokens),
      '--agents', String(settings.agents), '--memory-mib', String(settings.memoryMiB), '--cpus', String(settings.cpus),
      '--effort', settings.effort, `--logprobs=${settings.logprobs}`, '--capture-requests', '--dont-give-up',
      ...(settings.noBearerAuth ? ['--no-bearer-auth'] : []), ...(refute ? ['--refute', refute] : []),
    ],
  };
}
export function controllerEnv(apiKey: string | undefined, parent: NodeJS.ProcessEnv = process.env): NodeJS.ProcessEnv {
  const allowed = ['HOME', 'USER', 'LOGNAME', 'PATH', 'TMPDIR', 'TMP', 'TEMP', 'LANG', 'LC_ALL', 'LC_CTYPE',
    'XDG_RUNTIME_DIR', 'XDG_CACHE_HOME', 'DBUS_SESSION_BUS_ADDRESS', 'ELAN_HOME', 'CARGO_HOME', 'RUSTUP_HOME',
    'DOCKER_HOST', 'DOCKER_CONTEXT', 'DOCKER_CONFIG', 'DOCKER_TLS_VERIFY', 'DOCKER_CERT_PATH', 'SSH_AUTH_SOCK',
    'HTTPS_PROXY', 'HTTP_PROXY', 'ALL_PROXY', 'NO_PROXY', 'https_proxy', 'http_proxy', 'all_proxy', 'no_proxy'];
  const env: NodeJS.ProcessEnv = Object.fromEntries(allowed.filter(k => parent[k] !== undefined).map(k => [k, parent[k]]));
  if (apiKey) env.DEEPSEEK_API_KEY = apiKey;
  const home = parent.HOME;
  // A loopback model must never be routed through an inherited HTTP proxy.
  env.NO_PROXY = [parent.NO_PROXY, parent.no_proxy, 'localhost', '127.0.0.1', '::1', '[::1]'].filter(Boolean).join(',');
  env.no_proxy = env.NO_PROXY;
  env.PATH = [parent.ELAN_HOME ? path.join(parent.ELAN_HOME, 'bin') : home && path.join(home, '.elan/bin'), home && path.join(home, '.local/bin'), parent.PATH].filter(Boolean).join(path.delimiter);
  return env;
}
