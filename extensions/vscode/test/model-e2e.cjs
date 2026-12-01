// Real-model smoke check: pass the API key through private stdin, never argv/files.
// Requires the demo on the Linux host and its existing matching runtime.
const fs = require('node:fs/promises');
const path = require('node:path');
const readline = require('node:readline');
const { once } = require('node:events');
const { snapshotProject, projectSpec } = require('../dist/src/project');
const { buildInvocation } = require('../dist/src/invocation');
const { launchController } = require('../dist/src/controller');
const { TraceReader } = require('../dist/src/trace');
let secret = '', child;
async function main() {
  if (process.platform !== 'linux') throw new Error('Run the model smoke check on the Linux execution host.');
  console.log('Waiting for API key on private stdin; it will not be saved.');
  const input = readline.createInterface({ input: process.stdin, terminal: false });
  secret = String((await once(input, 'line'))[0]).trim(); input.close(); process.stdin.pause();
  if (!secret) throw new Error('No API key supplied.');
  const response = await fetch('https://api.deepseek.com/models', { headers: { Authorization: `Bearer ${secret}` }, redirect: 'error', signal: AbortSignal.timeout(20000) });
  if (!response.ok) throw new Error(`DeepSeek model access failed (HTTP ${response.status}).`);
  const models = await response.json();
  const model = models.data?.find(m => m.id === 'deepseek-flash');
  if (!model) throw new Error('The API key cannot access deepseek-flash.');
  console.log(`Using ${model.name || model.id} through the Responses API.`);
  const home = process.env.HOME;
  const project = path.join(home, 'eureka-local-demo');
  const directory = path.join(project, '.eureka/runs', `deepseek-${Date.now()}`);
  await fs.mkdir(path.join(directory, 'store'), { recursive: true, mode: 0o700 });
  const spec = await projectSpec(project);
  await snapshotProject(project, path.join(directory, 'template'), spec, spec.files);
  const settings = { harnessPath: path.join(home, '.local/share/eureka-vscode-preview/checked-harness'), packagesPath: path.join(home, 'eureka-dev/lean-packages-dev'), image: 'eureka-lean:dev', baseUrl: 'https://api.deepseek.com', model: 'deepseek-flash', noBearerAuth: false, logprobs: false, maxTurns: 6, maxOutputTokens: 2048, agents: 1, memoryMiB: 2048, cpus: 1, effort: 'low' };
  const invocation = buildInvocation(settings, directory, 'autoprove', 'Complete both Demo.add_comm_nat and Demo.two_mul_eq in Demo.lean without changing their statements. Nat.add_comm and Nat.two_mul are available. Use write_file or apply_patch to update Demo.lean, then submit. Keep this smoke check short.');
  child = launchController(invocation, directory, secret);
  const timeout = setTimeout(() => child.kill('SIGTERM'), 150000);
  let code;
  try { [code] = await once(child, 'close'); } finally { clearTimeout(timeout); }
  const reader = new TraceReader(path.join(directory, 'trace.jsonl')); await reader.read();
  const attempts = [...reader.agents.values()].map(a => ({ id: a.id, status: a.status, turns: a.turns, candidate: a.candidate }));
  const result = { status: attempts.some(a => a.status === 'verified') ? 'verified' : 'not_verified', model: model.id, modelName: model.name, exitCode: code, usage: reader.usage, attempts, directory };
  await fs.writeFile(path.join(directory, 'model-test-result.json'), JSON.stringify(result, null, 2) + '\n', { mode: 0o600 });
  console.log(JSON.stringify(result));
  if (result.status !== 'verified') throw new Error(`The bounded proof check did not verify. Inspect ${path.join(directory, 'run.log')}.`);
}
process.on('SIGINT', () => child?.kill('SIGTERM'));
main().catch(error => { const message = String(error?.message || error); console.error(secret ? message.replaceAll(secret, '[redacted]') : message); process.exitCode = 1; });
