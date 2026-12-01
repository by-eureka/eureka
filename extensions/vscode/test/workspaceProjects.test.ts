import { test } from 'node:test';
import * as assert from 'node:assert/strict';
import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import * as os from 'node:os';
import { lakeProjectRoot, workspaceProject } from '../src/workspaceProjects';
const verification = { challenge_module: 'EurekaVSCode.Challenge', solution_module: 'EurekaVSCode.Solution', theorem_names: ['Demo.target'], permitted_axioms: ['propext'] };
test('nested StochBench files resolve to their own scope while legacy copies retain the parent scope', async t => {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'eureka-project-picker-')); t.after(() => fs.rm(root, { recursive: true, force: true }));
  const nested = path.join(root, 'datasets/stochbench/q38');
  for (const [dir, file] of [[root, 'Demo.lean'], [nested, 'Proofs/Solution.lean']]) {
    await fs.mkdir(path.join(dir, '.eureka'), { recursive: true }); await fs.mkdir(path.dirname(path.join(dir, file)), { recursive: true });
    await fs.writeFile(path.join(dir, 'lean-toolchain'), 'leanprover/lean4:v4.35.0\n');
    await fs.writeFile(path.join(dir, '.eureka/project.json'), JSON.stringify({ proof_files: [file], verification }));
    await fs.writeFile(path.join(dir, file), 'theorem target : True := by sorry\n');
  }
  const legacy = path.join(root, 'datasets/stochbench/Q38.lean'); await fs.writeFile(legacy, '-- old convenience copy');
  assert.equal(await lakeProjectRoot(legacy, root), root);
  assert.deepEqual((await workspaceProject(root))?.files, ['Demo.lean']);
  const source = path.join(nested, 'Proofs/Solution.lean');
  assert.equal(await lakeProjectRoot(source, root), nested);
  assert.equal(await lakeProjectRoot(source, nested), nested);
  assert.deepEqual((await workspaceProject(nested))?.files, ['Proofs/Solution.lean']);
  assert.equal((await workspaceProject(nested))?.toolchain, 'v4.35.0');
  assert.equal(await lakeProjectRoot(path.join(path.dirname(root), 'other'), root), undefined);
  assert.equal(await fs.readFile(legacy, 'utf8'), '-- old convenience copy');
});
test('automatic project discovery bounds metadata and rejects redirected files and project roots', async t => {
  const { execFile } = await import('node:child_process'); const { promisify } = await import('node:util');
  const base = await fs.mkdtemp(path.join(os.tmpdir(), 'eureka-discovery-')); t.after(() => fs.rm(base, { recursive: true, force: true }));
  const root = path.join(base, 'workspace'), outside = path.join(base, 'outside');
  for (const dir of [root, outside]) { await fs.mkdir(dir); await fs.writeFile(path.join(dir, 'lean-toolchain'), 'leanprover/lean4:v4.35.0'); await fs.writeFile(path.join(dir, 'config.json'), JSON.stringify(verification)); }
  await fs.writeFile(path.join(outside, 'Proof.lean'), '-- outside source'); await fs.writeFile(path.join(outside, 'proof-files.json'), '["Proof.lean"]');
  await fs.symlink(outside, path.join(root, 'linked-project'));
  assert.equal(await lakeProjectRoot(path.join(root, 'linked-project/Proof.lean'), root), undefined);
  assert.equal(await workspaceProject(path.join(root, 'linked-project'), root), undefined);
  const alias = path.join(base, 'workspace-alias'); await fs.symlink(root, alias);
  assert.equal(await lakeProjectRoot(alias, alias), alias, 'An explicitly opened workspace can itself be a symlink alias');
  await fs.symlink(path.join(outside, 'proof-files.json'), path.join(root, 'proof-files.json'));
  await assert.rejects(workspaceProject(root)); await fs.unlink(path.join(root, 'proof-files.json'));
  await fs.writeFile(path.join(root, 'proof-files.json'), ' '.repeat(256 * 1024 + 1)); await assert.rejects(workspaceProject(root), /bounded regular/);
  await fs.writeFile(path.join(root, 'proof-files.json'), JSON.stringify(Array.from({ length: 513 }, (_, i) => `Proof${i}.lean`))); await assert.rejects(workspaceProject(root), /512/);
  await fs.unlink(path.join(root, 'proof-files.json'));
  await promisify(execFile)('mkfifo', [path.join(root, 'proof-files.json')]);
  await assert.rejects(workspaceProject(root), /bounded regular/); // Nonblocking descriptor open must not hang on FIFO.
  assert.equal(await fs.readFile(path.join(outside, 'Proof.lean'), 'utf8'), '-- outside source');
});
