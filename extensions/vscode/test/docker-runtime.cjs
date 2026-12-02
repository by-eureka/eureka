// Real Docker/Beam/Lean; scripted model only. Run after npm run compile.
const fs = require('node:fs/promises');
const path = require('node:path');
const http = require('node:http');
const { randomUUID } = require('node:crypto');
const { once } = require('node:events');
const assert = require('node:assert/strict');
const { prepareDockerRuntime, verifyDockerRuntime, dockerCommand, ensureDockerRunStopped } = require('../dist/src/docker');
const { launchController, stopController } = require('../dist/src/controller');
const { snapshotProject, projectSpec } = require('../dist/src/project');
const { buildInvocation } = require('../dist/src/invocation');
const { TraceReader } = require('../dist/src/trace');

async function main() {
  const image = process.env.EUREKA_TEST_IMAGE;
  const storage = process.env.EUREKA_TEST_DOCKER_STORAGE;
  assert.ok(image && storage, 'Set EUREKA_TEST_IMAGE and EUREKA_TEST_DOCKER_STORAGE (a fresh local directory).');
  await fs.mkdir(storage, { recursive: true, mode: 0o700 });
  const runtime = await prepareDockerRuntime(image);
  await verifyDockerRuntime(runtime, storage);
  console.log('PASS image preflight and independent verification');
  const project = path.join(storage, 'project');
  await fs.cp(path.resolve(__dirname, '../../../examples/core'), project, { recursive: true, errorOnExist: true, force: false });
  const original = await fs.readFile(path.join(project, 'Proofs/Solution.lean'), 'utf8');
  const proof = 'theorem add_comm_nat (a b : Nat) : a + b = b + a := Nat.add_comm a b\n\ntheorem two_mul_eq (n : Nat) : 2 * n = n + n := Nat.two_mul n\n';
  let mode = 'prove', requests = 0;
  const server = http.createServer(async (req, res) => {
    let body = ''; for await (const chunk of req) body += chunk;
    const input = JSON.parse(body); assert.ok(input.tools); requests++;
    assert.equal(req.headers.authorization, 'Bearer fixture-only-not-a-real-key');
    const call = (name, args) => ({ type: 'function_call', call_id: `test-${requests}-${name}`, name, arguments: JSON.stringify(args) });
    const items = mode === 'prove' ? [call('write_file', { path: 'Proofs/Solution.lean', content: proof }), call('submit', {})] : [{ type: 'message', role: 'assistant', content: [{ type: 'output_text', text: 'Keep checking.' }] }];
    const events = [...items.map(item => ({ type: 'response.output_item.done', item })), { type: 'response.completed', response: { usage: { input_tokens: 11, output_tokens: 7 } } }];
    res.writeHead(200, { 'Content-Type': 'text/event-stream' }); res.end(events.map(e => `data: ${JSON.stringify(e)}\n\n`).join(''));
  });
  server.listen(0, '127.0.0.1'); await once(server, 'listening');
  const settings = { harnessPath: '/opt/eureka', packagesPath: '/opt/eureka/packages', image: runtime.image, baseUrl: `http://127.0.0.1:${server.address().port}`, model: 'scripted', noBearerAuth: false, logprobs: false, maxTurns: 10000, maxOutputTokens: 256, agents: 1, memoryMiB: 2048, cpus: 1, effort: 'high' };
  const children = [];
  async function start() {
    const directory = path.join(storage, 'runs', randomUUID());
    await fs.mkdir(path.join(directory, 'store'), { recursive: true, mode: 0o700 });
    await snapshotProject(project, path.join(directory, 'template'), await projectSpec(project), ['Proofs/Solution.lean']);
    const child = launchController(buildInvocation(settings, directory, 'autoprove', 'Prove the configured theorems.'), directory, 'fixture-only-not-a-real-key', { storage, runtime });
    children.push(child);
    return { directory, child, closed: once(child, 'close'), reader: new TraceReader(path.join(directory, 'trace.jsonl')) };
  }
  const deadline = setTimeout(() => { for (const child of children) if (child.exitCode === null) stopController(child); }, 240000);
  try {
    const proved = await start(); const [code] = await proved.closed;
    assert.equal(code, 0, await fs.readFile(path.join(proved.directory, 'run.log'), 'utf8'));
    await proved.reader.read();
    const agent = [...proved.reader.agents.values()].find(a => a.status === 'verified'); assert.ok(agent);
    assert.equal(await fs.readFile(agent.candidate, 'utf8'), proof);
    await ensureDockerRunStopped(proved.directory);
    console.log('PASS scripted model → Beam → independent verifier → candidate');
    for (const [name, source] of [
      ['sorry', proof.replace('Nat.add_comm a b', 'by sorry')],
      ['changed statement', proof.replace('a + b = b + a := Nat.add_comm a b', 'True := trivial')],
      ['extra axiom', 'axiom cheat (a b : Nat) : a + b = b + a\n' + proof.replace('Nat.add_comm a b', 'cheat a b')],
      ['dependency write', '#eval IO.FS.writeFile ".lake/packages/forbidden" "changed"\n' + proof],
    ]) {
      const directory = path.join(storage, 'runs', randomUUID());
      await fs.mkdir(path.join(directory, 'store'), { recursive: true, mode: 0o700 });
      await snapshotProject(project, path.join(directory, 'template'), await projectSpec(project), ['Proofs/Solution.lean']);
      const candidate = path.join(directory, 'candidate.lean'); await fs.writeFile(candidate, source);
      const invocation = buildInvocation(settings, directory, 'autoprove', 'Verification only.');
      invocation.args.push('--verify-only', candidate);
      const child = launchController(invocation, directory, undefined, { storage, runtime }); children.push(child);
      const [code] = await once(child, 'close');
      const log = await fs.readFile(path.join(directory, 'run.log'), 'utf8');
      assert.notEqual(code, 0, name);
      assert.match(log, /rejected/i, name + ': ' + log);
      await ensureDockerRunStopped(directory);
      console.log('PASS rejects ' + name);
    }
    mode = 'wait'; const stopped = await start();
    for (let i = 0; i < 600; i++) {
      await stopped.reader.read();
      if (stopped.reader.events.some(e => e.event === 'model')) break;
      if (stopped.child.exitCode !== null) throw new Error(await fs.readFile(path.join(stopped.directory, 'run.log'), 'utf8'));
      await new Promise(r => setTimeout(r, 100));
    }
    assert.ok(stopped.reader.events.some(e => e.event === 'model'));
    const id = path.basename(stopped.directory);
    const containers = (await dockerCommand(['ps', '-q', '--filter', 'label=eureka.controller=' + id])).stdout.trim().split(/\s+/).filter(Boolean);
    assert.ok(containers.length);
    for (const container of containers) {
      const info = JSON.parse((await dockerCommand(['inspect', container])).stdout)[0];
      assert.equal(info.HostConfig.Privileged, false);
      assert.equal(info.HostConfig.NetworkMode, 'none');
      assert.ok(!info.Mounts.some(m => m.Destination.includes('docker.sock')));
      assert.ok(!JSON.stringify(info.Config.Env).includes('fixture-only'));
    }
    stopController(stopped.child); await stopped.closed; await stopped.reader.read();
    assert.ok([...stopped.reader.agents.values()].some(a => a.candidate));
    await ensureDockerRunStopped(stopped.directory);
    assert.equal(await fs.readFile(path.join(project, 'Proofs/Solution.lean'), 'utf8'), original);
    console.log('PASS credential separation, cancellation saves candidate, container cleanup, workspace unchanged');
    const disconnected = await start();
    for (let i = 0; i < 600; i++) {
      await disconnected.reader.read();
      if (disconnected.reader.events.some(e => e.event === 'model')) break;
      if (disconnected.child.exitCode !== null) throw new Error(await fs.readFile(path.join(disconnected.directory, 'run.log'), 'utf8'));
      await new Promise(r => setTimeout(r, 100));
    }
    assert.ok(disconnected.reader.events.some(e => e.event === 'model'));
    disconnected.child.kill('SIGKILL'); await disconnected.closed;
    let cleaned = false;
    for (let i = 0; i < 30; i++) {
      try { await ensureDockerRunStopped(disconnected.directory); cleaned = true; break; } catch { await new Promise(r => setTimeout(r, 500)); }
    }
    if (!cleaned) await dockerCommand(['kill', '--signal', 'TERM', 'eureka-controller-' + path.basename(disconnected.directory)]);
    assert.ok(cleaned, 'Closing the Docker client must stop the controller and its workers');
    console.log('PASS abrupt Docker client disconnect cleans up');
  } finally { clearTimeout(deadline); for (const child of children) if (child.exitCode === null) stopController(child); await new Promise(r => server.close(r)); }
}
main().catch(e => { console.error(e); process.exitCode = 1; });
