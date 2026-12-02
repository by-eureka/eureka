import { test } from 'node:test';
import * as assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { execFileSync } from 'node:child_process';
import { compatibleProject, installProfile, RuntimeLock, setupPlatform } from '../src/setup';
const lock: RuntimeLock = JSON.parse(fs.readFileSync(path.resolve(__dirname, '../../runtime-lock.json'), 'utf8'));
test('managed setup isolates pinned runtimes and refuses incompatible project/compiler pins', () => {
  const profile = installProfile('/private storage', lock);
  assert.ok(profile.source.startsWith('/private storage/runtimes/')); assert.ok(profile.image.startsWith('eureka-vscode:'));
  const core = installProfile('/private storage', lock, true);
  assert.notEqual(core.root, profile.root); assert.notEqual(core.image, profile.image);
  assert.throws(() => installProfile('/tmp', { ...lock, harnessRevision: 'dev; shell command' }));
  assert.equal(compatibleProject(lock, lock.leanToolchain, { packages: lock.packages }), undefined);
  assert.match(compatibleProject(lock, 'leanprover/lean4:v4.34.0', { packages: [] })!, /preserve|matching runtime/);
  assert.match(compatibleProject(lock, lock.leanToolchain, { packages: [{ name: 'mathlib', type: 'git', rev: 'different' }] })!, /different prepared runtime/);
  assert.equal(setupPlatform('linux').supported, true); assert.equal(setupPlatform('darwin').supported, true);
  assert.equal(setupPlatform('win32').supported, false);
});
test('packaged installer parses as bash and rejects invalid input before touching installation paths', () => {
  const script = path.resolve(__dirname, '../../scripts/setup-linux.sh');
  execFileSync('/bin/bash', ['-n', script]);
  assert.throws(() => execFileSync('/bin/bash', [script, '--root', 'relative-path'], { stdio: 'pipe' }), /Command failed/);
});
