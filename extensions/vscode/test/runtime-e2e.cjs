// Opt-in integration: real Docker/Beam/verifier, scripted loopback model, no API key.
// Uses an existing matching runtime. It never installs OS tools or rebuilds images.
const fs = require('node:fs/promises');
const path = require('node:path');
const http = require('node:http');
const assert = require('node:assert/strict');
const { once } = require('node:events');
const { promisify } = require('node:util');
const { execFile, spawn } = require('node:child_process');
const { snapshotProject, projectSpec } = require('../dist/src/project');
const { buildInvocation, controllerEnv } = require('../dist/src/invocation');
const { launchController, stopController } = require('../dist/src/controller');
const { TraceReader } = require('../dist/src/trace');
const { candidateReceipt, checkCandidateReceipt } = require('../dist/src/candidate');
const { macInstance, guestCommand, limaExecutable } = require('../dist/src/macos');
const runCommand = promisify(execFile);
async function main() {
  const macStorage = process.platform === 'darwin' ? process.env.EUREKA_TEST_MAC_STORAGE : undefined;
  assert.ok(process.platform === 'linux' || macStorage, 'On macOS set EUREKA_TEST_MAC_STORAGE to the extension storage path.');
  const harnessPath = process.env.EUREKA_TEST_HARNESS;
  const packagesPath = process.env.EUREKA_TEST_PACKAGES;
  const image = process.env.EUREKA_TEST_IMAGE;
  const output = process.env.EUREKA_TEST_OUTPUT;
  assert.ok(harnessPath && packagesPath && image && output, 'Set EUREKA_TEST_HARNESS, EUREKA_TEST_PACKAGES, EUREKA_TEST_IMAGE, EUREKA_TEST_OUTPUT.');
  if (macStorage) assert.equal(path.dirname(path.resolve(output)), path.join(macStorage, 'runs'), 'Use a fresh child of the mounted runs directory');
  await fs.mkdir(output, { recursive: true, mode: 0o700 });
  const project = path.join(output, 'project');
  await fs.mkdir(project, { mode: 0o700 });
  for (const file of ['lean-toolchain', 'lakefile.toml', 'lake-manifest.json', 'config.json', 'Proofs.lean', 'Proofs/Challenge.lean', 'Proofs/Solution.lean']) {
    const destination = path.join(project, file); await fs.mkdir(path.dirname(destination), { recursive: true });
    await fs.copyFile(path.join(macStorage ? path.resolve(__dirname, '../../..') : harnessPath, 'examples/core', file), destination);
  }
  const proof = 'theorem add_comm_nat (a b : Nat) : a + b = b + a := Nat.add_comm a b\n\ntheorem two_mul_eq (n : Nat) : 2 * n = n + n := Nat.two_mul n\n';
  const original = await fs.readFile(path.join(project, 'Proofs/Solution.lean'), 'utf8');
  let mode = 'prove', requests = 0;
  const calls = (name, args) => ({ type: 'function_call', call_id: `call-${requests}-${name}`, name, arguments: JSON.stringify(args) });
  const server = http.createServer(async (req, res) => {
    try {
      let body = ''; for await (const chunk of req) body += chunk;
      const input = JSON.parse(body); requests++;
      assert.ok(Array.isArray(input.tools)); assert.equal(req.url, '/responses');
      const items = mode === 'prove' ? [calls('write_file', { path: 'Proofs/Solution.lean', content: proof }), calls('submit', {})] : [{ type: 'message', role: 'assistant', content: [{ type: 'output_text', text: 'Continue checking the current proof.' }] }];
      const events = [...items.map(item => ({ type: 'response.output_item.done', item })), { type: 'response.completed', response: { usage: { input_tokens: 11, output_tokens: 7 } } }];
      res.writeHead(200, { 'Content-Type': 'text/event-stream' }); res.end(events.map(e => `data: ${JSON.stringify(e)}\n\n`).join(''));
    } catch (e) { res.writeHead(500); res.end(String(e)); }
  });
  server.listen(0, '127.0.0.1'); await once(server, 'listening');
  // The fixture listens on the Mac. Give this test an isolated guest-loopback
  // forward on a fresh SSH connection; closing stdin tears it down.
  let tunnel;
  if (macStorage) {
    const instance = macInstance(macStorage);
    const { stdout } = await runCommand(limaExecutable(), ['list', instance, '--format', '{{.Dir}}']);
    const port = server.address().port;
    tunnel = spawn('/usr/bin/ssh', ['-F', path.join(stdout.trim(), 'ssh.config'), '-o', 'ControlPath=none', '-o', 'BatchMode=yes',
      '-o', 'ExitOnForwardFailure=yes', '-R', `127.0.0.1:${port}:127.0.0.1:${port}`, 'lima-' + instance, 'echo ready && cat'], { stdio: ['pipe', 'pipe', 'inherit'] });
    const ready = await Promise.race([once(tunnel.stdout, 'data').then(([data]) => data.toString().trim()),
      once(tunnel, 'exit').then(() => 'SSH exited')]);
    if (ready !== 'ready') { tunnel.stdin.end(); server.close(); throw new Error('Test loopback forward failed: ' + ready); }
  }
  const settings = { harnessPath, packagesPath, image, baseUrl: `http://127.0.0.1:${server.address().port}`, model: 'scripted-security-test', noBearerAuth: true, logprobs: false, maxTurns: 10000, maxOutputTokens: 256, agents: 1, memoryMiB: 2048, cpus: 1, effort: 'high' };
  const children = [];
  async function start(name) {
    const directory = path.join(output, name); await fs.mkdir(path.join(directory, 'store'), { recursive: true, mode: 0o700 });
    await snapshotProject(project, path.join(directory, 'template'), await projectSpec(project), ['Proofs/Solution.lean']);
    const invocation = buildInvocation(settings, directory, 'autoprove', 'Complete the configured proofs.');
    const child = launchController(invocation, directory, undefined, macStorage); children.push(child);
    const closed = once(child, 'close'); await once(child, 'spawn');
    return { child, closed, directory, reader: new TraceReader(path.join(directory, 'trace.jsonl')) };
  }
  const timeout = setTimeout(() => { for (const child of children) stopController(child); }, 150000);
  try {
    const proved = await start('verified');
    const [code] = await proved.closed;
    if (code !== 0) throw new Error(`Harness failed: ${await fs.readFile(path.join(proved.directory, 'run.log'), 'utf8')}`);
    await proved.reader.read();
    const agent = [...proved.reader.agents.values()].find(a => a.status === 'verified'); assert.ok(agent, 'Independent Lean verification succeeded');
    const text = await fs.readFile(agent.candidate, 'utf8'); assert.equal(text, proof);
    const receipt = candidateReceipt('verified', [{ file: 'Proofs/Solution.lean', text }]);
    assert.equal(checkCandidateReceipt(receipt, [{ file: 'Proofs/Solution.lean', text }]), true);
    assert.throws(() => checkCandidateReceipt(receipt, [{ file: 'Proofs/Solution.lean', text: text + '\n-- modified' }]));
    mode = 'wait';
    const stopped = await start('cancelled');
    let started = false;
    for (let i = 0; i < 600; i++) {
      await stopped.reader.read();
      if (stopped.reader.events.some(e => e.event === 'model')) { started = true; break; }
      await new Promise(r => setTimeout(r, 100));
    }
    assert.ok(started, 'A real sandbox/model turn started before cancellation');
    stopController(stopped.child); await stopped.closed; await stopped.reader.read();
    assert.ok([...stopped.reader.agents.values()].some(a => a.candidate), 'Cancellation saved a candidate');
    for (const run of [proved, stopped]) {
      const log = await fs.readFile(path.join(run.directory, 'run.log'), 'utf8');
      const pool = /pool: (.+)/.exec(log)?.[1]; assert.ok(pool);
      const args = ['ps', '-aq', '--filter', `label=harness.run=${path.basename(pool)}`];
      const { stdout } = macStorage ? await runCommand(limaExecutable(), guestCommand(macStorage, 'docker', ...args)) : await runCommand('docker', args, { env: controllerEnv(undefined) });
      assert.equal(stdout.trim(), '', 'All containers belonging to this run were removed');
    }
    assert.equal(await fs.readFile(path.join(project, 'Proofs/Solution.lean'), 'utf8'), original, 'Workspace source was not changed');
    const result = { status: 'passed', platform: process.platform, arch: process.arch, harnessPath, image, verified: true, cancellationSavedCandidate: true, containersCleaned: true, workspaceUnchanged: true, candidateModificationRejected: true, scriptedRequests: requests };
    await fs.writeFile(path.join(output, 'runtime-e2e-result.json'), JSON.stringify(result, null, 2) + '\n', { mode: 0o600 });
    console.log(JSON.stringify(result));
  } finally { tunnel?.stdin.end(); clearTimeout(timeout); for (const child of children) if (child.exitCode === null) stopController(child); await new Promise(resolve => server.close(resolve)); }
}
main().catch(e => { console.error(e); process.exitCode = 1; });
