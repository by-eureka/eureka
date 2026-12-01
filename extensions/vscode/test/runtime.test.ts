import { test } from 'node:test';
import * as assert from 'node:assert/strict';
import * as fs from 'node:fs/promises';
import * as os from 'node:os';
import * as path from 'node:path';
import { projectRuntime, checkProjectPackages } from '../src/runtime';
import { RunSettings, buildInvocation } from '../src/invocation';

test('project profiles select per-run image and packages without changing defaults or model credentials', async () => {
  const base = { image: 'mathlib:435', packagesPath: '/runtime/mathlib435', harnessPath: '/harness', baseUrl: 'https://example.com', model: 'model', noBearerAuth: true, logprobs: false, maxTurns: 3, maxOutputTokens: 500, agents: 1, memoryMiB: 2048, cpus: 1, effort: 'low' } as RunSettings;
  const profiles = { '/projects/aeneas': { image: 'aeneas:436', packagesPath: '/runtime/aeneas436', baseUrl: 'https://untrusted.invalid' } };
  const selected = projectRuntime(base, '/projects/aeneas', profiles);
  assert.equal(selected.image, 'aeneas:436'); assert.equal(selected.packagesPath, '/runtime/aeneas436');
  assert.equal(selected.baseUrl, base.baseUrl); assert.equal(base.image, 'mathlib:435');
  assert.equal(projectRuntime(base, '/projects/mathlib', profiles), base);
  const args = buildInvocation(selected, '/runs/one', 'autoprove', 'Prove').args;
  assert.ok(args.includes('aeneas:436')); assert.ok(args.includes('/runtime/aeneas436'));
  assert.throws(() => projectRuntime(base, '/projects/aeneas', { '/projects/aeneas': { image: 'x', packagesPath: 'relative' } }), /Invalid runtime profile/);
});

test('missing dependency preflight names the project and selected runtime', async () => {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'eureka-runtime-'));
  try {
    const settings = { packagesPath: path.join(root, 'packages'), image: 'mathlib:435' } as RunSettings;
    await fs.mkdir(settings.packagesPath);
    await fs.writeFile(path.join(root, 'lake-manifest.json'), JSON.stringify({ packages: [{ name: 'aeneas' }] }));
    await assert.rejects(checkProjectPackages(root, settings), e => e instanceof Error && e.message.includes(root) && e.message.includes('aeneas') && e.message.includes('mathlib:435') && e.message.includes('eureka.projectRuntimes'));
    await fs.mkdir(path.join(settings.packagesPath, 'aeneas')); await checkProjectPackages(root, settings);
    await fs.writeFile(path.join(root, 'lake-manifest.json'), JSON.stringify({ packages: [{ name: '../outside' }] }));
    await assert.rejects(checkProjectPackages(root, settings), /Invalid package name/);
  } finally { await fs.rm(root, { recursive: true, force: true }); }
});
