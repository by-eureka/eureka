import { test } from 'node:test';
import * as assert from 'node:assert/strict';
import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import * as os from 'node:os';
import { candidateReceipt, checkCandidateReceipt, reviewDocumentName } from '../src/candidate';
import { endpoint, controllerEnv } from '../src/invocation';
import { readArtifact, readBeneath } from '../src/paths';
import { normalizeEvent, TraceReader, TRACE_LIMITS } from '../src/trace';

test('only HTTPS or literal loopback HTTP may carry model traffic', () => {
  for (const value of ['http://192.168.1.1/v1', 'http://api.example/v1', 'http://127.0.0.1.evil.example/v1', 'http://localhost.evil.example/v1']) assert.throws(() => endpoint(value), /HTTPS/);
  for (const value of ['http://127.0.0.1:8421/v1', 'http://[::1]:8421/v1', 'http://localhost:8421/v1', 'https://api.example/v1']) assert.ok(endpoint(value));
  const env = controllerEnv('selected', { PATH: '/bin', HOME: '/home/user', GITHUB_TOKEN: 'unrelated-secret', BASH_ENV: '/untrusted/script', PYTHONPATH: '/untrusted', NODE_OPTIONS: '--require=untrusted', DOCKER_CONTEXT: 'default' });
  assert.equal(env.GITHUB_TOKEN, undefined); assert.equal(env.BASH_ENV, undefined); assert.equal(env.NODE_OPTIONS, undefined); assert.equal(env.PYTHONPATH, undefined); assert.equal(env.DOCKER_CONTEXT, 'default');
});
test('candidate receipts reject modified bytes and absent receipts never certify source', () => {
  const sources = [{ file: 'Demo.lean', text: '#eval IO.println "untrusted code"' }];
  const receipt = candidateReceipt('verified', sources);
  assert.equal(checkCandidateReceipt(JSON.parse(JSON.stringify(receipt)), sources), true);
  assert.equal(checkCandidateReceipt(undefined, sources), false);
  assert.throws(() => checkCandidateReceipt(receipt, [{ ...sources[0], text: 'changed' }]), /changed/);
  assert.ok(reviewDocumentName('Demo/Proof.lean').endsWith('.txt'));
});
test('hostile trace bounds retained records, agent count, nested data and historical pages', async t => {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'eureka-trace-limit-'));
  t.after(() => fs.rm(root, { recursive: true, force: true }));
  const reader = new TraceReader(path.join(root, 'trace.jsonl'));
  const lines = Array.from({ length: TRACE_LIMITS.maxEvents + 40 }, (_, i) => JSON.stringify({ event: 'model', attempt: `agent-${i}`, turn: i, text: 'body', usage: { output_tokens: 1 } }) + '\n');
  await fs.writeFile(reader.file, lines.join('')); await reader.read();
  assert.equal(reader.events.length, TRACE_LIMITS.maxEvents); assert.equal(reader.agents.size, TRACE_LIMITS.maxAgents); assert.ok(reader.agentLimitReached); assert.equal(reader.droppedEvents, 40);
  const hostile = normalizeEvent(1, { event: 'unknown', nested: Array.from({ length: 1000 }, () => ({ content: 'x'.repeat(10000) })) });
  assert.ok(JSON.stringify(hostile).length < 20000);
  assert.ok(reader.hasEarlier); await reader.previousPage(); assert.ok(reader.historyEvents.length <= TRACE_LIMITS.maxEvents); assert.equal((await reader.rawEvent(reader.historyEvents[0].seq)).turn, 0);
  reader.clearHistory(); assert.equal(reader.historyActive, false);
});
test('bounded descriptor reads reject symlink components and oversized source files', async t => {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'eureka-file-limit-'));
  t.after(() => fs.rm(root, { recursive: true, force: true }));
  await fs.mkdir(path.join(root, 'project')); await fs.mkdir(path.join(root, 'outside'));
  await fs.writeFile(path.join(root, 'project', 'Safe.lean'), 'safe'); await fs.writeFile(path.join(root, 'outside', 'Secret.lean'), 'secret');
  await fs.symlink(path.join(root, 'outside'), path.join(root, 'project', 'Linked'));
  assert.equal(await readArtifact(path.join(root, 'project'), path.join(root, 'project', 'Safe.lean')), 'safe');
  await assert.rejects(readBeneath(path.join(root, 'project'), 'Linked/Secret.lean', 100));
  await assert.rejects(readBeneath(path.join(root, 'project'), 'Safe.lean', 1));
});
