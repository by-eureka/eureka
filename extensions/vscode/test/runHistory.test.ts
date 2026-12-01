import { test, TestContext } from 'node:test';
import * as assert from 'node:assert/strict';
import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import * as os from 'node:os';
import { randomUUID } from 'node:crypto';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { HistoryRun, defaultHistoryFilter, historyPage, checkRunDeletion, deleteRunFiles, recoverRuns, writeRunMetadata, deletedRunIds, rememberRunDeletion, validHistoryRun } from '../src/runHistory';
async function temp(t: TestContext) { const root = await fs.mkdtemp(path.join(os.tmpdir(), 'eureka-history-')); t.after(() => fs.rm(root, { recursive: true, force: true })); return root; }
function run(storage: string, extra: Partial<HistoryRun> = {}): HistoryRun { const id = randomUUID(); return { id, directory: path.join(storage, 'runs', id), root: '/project', files: ['Proof.lean'], workflow: 'autoprove', started: Date.now(), status: 'completed', ...extra }; }
async function save(r: HistoryRun) { await fs.mkdir(r.directory, { recursive: true }); await fs.writeFile(path.join(r.directory, 'run.json'), JSON.stringify(r)); }
test('history searches all 1500 runs and bounds each page, with project/status filters and pinned ordering', () => {
  const runs = Array.from({ length: 1500 }, (_, i) => run('/storage', { started: i, prompt: `Prove theorem_${i}`, root: i % 2 ? '/aeneas' : '/mathlib', status: i % 3 ? 'completed' : 'failed' }));
  runs[0].pinned = true;
  let page = historyPage(runs, defaultHistoryFilter(), new Set());
  assert.equal(page.total, 1500); assert.equal(page.pages, 30); assert.equal(page.items.length, 50); assert.equal(page.items[0].id, runs[0].id); assert.equal(page.items[1].id, runs[1499].id);
  page = historyPage(runs, { ...defaultHistoryFilter(), query: 'theorem_12 aeneas', status: 'completed' }, new Set());
  assert.ok(page.matched > 0); assert.ok(page.items.every(r => r.root === '/aeneas' && r.status === 'completed' && r.title.includes('theorem_12')));
  assert.equal(historyPage(runs, { ...defaultHistoryFilter(), query: 'theorem_0', project: '/mathlib' }, new Set()).items[0].id, runs[0].id);
  assert.equal(historyPage(runs, { ...defaultHistoryFilter(), status: 'active' }, new Set([runs[88].id])).items[0].id, runs[88].id);
  assert.equal(historyPage(runs, { ...defaultHistoryFilter(), page: 10000 }, new Set()).filter.page, 29);
});
test('recovery retains older runs, validates metadata, and atomic saves do not follow run.json symlinks', async t => {
  const storage = await temp(t), records = Array.from({ length: 125 }, (_, i) => run(storage, { started: i }));
  await Promise.all(records.map(save));
  const malformed = run(storage); await save(malformed); await fs.writeFile(path.join(malformed.directory, 'run.json'), JSON.stringify({ ...malformed, prompt: { bad: true } }));
  assert.equal(validHistoryRun({ ...malformed, noteSources: {} }), false);
  const recovered = await recoverRuns(storage, records.slice(0, 100)); assert.equal(recovered.length, 25);
  const outside = path.join(storage, 'source.lean'); await fs.writeFile(outside, 'keep');
  const r = records[0]; await fs.unlink(path.join(r.directory, 'run.json')); await fs.symlink(outside, path.join(r.directory, 'run.json'));
  r.title = 'A useful proof'; await writeRunMetadata(storage, r, JSON.stringify(r));
  assert.equal(await fs.readFile(outside, 'utf8'), 'keep'); assert.equal((await recoverRuns<HistoryRun>(storage, [])).find(v => v.id === r.id)?.title, r.title);
});
test('deletion affects only owned UUID artifacts; imports, workspace files and symlink targets survive', async t => {
  const storage = await temp(t), r = run(storage); await save(r);
  const source = path.join(storage, 'workspace'); await fs.mkdir(source); await fs.writeFile(path.join(source, 'Proof.lean'), 'keep');
  await fs.symlink(source, path.join(r.directory, 'redirect'));
  await deleteRunFiles(storage, r, false);
  assert.equal(await fs.readFile(path.join(source, 'Proof.lean'), 'utf8'), 'keep'); await assert.rejects(fs.stat(r.directory), { code: 'ENOENT' });
  const imported = run(storage, { directory: source, root: undefined }); await deleteRunFiles(storage, imported, false);
  const forged = run(storage, { directory: source }); await deleteRunFiles(storage, forged, false);
  assert.equal(await fs.readFile(path.join(source, 'Proof.lean'), 'utf8'), 'keep');
  const redirected = run(storage); await fs.symlink(source, redirected.directory); await assert.rejects(deleteRunFiles(storage, redirected, false), /symlink/);
});
test('live and ambiguous detached controllers cannot be deleted; confirmed exited controllers can', async t => {
  const storage = await temp(t), r = run(storage); await save(r);
  await assert.rejects(checkRunDeletion(storage, r, true), /Stop/);
  r.status = 'starting'; await assert.rejects(checkRunDeletion(storage, r, false), /Stop/);
  r.status = 'controller unavailable'; await save(r);
  await assert.rejects(checkRunDeletion(storage, r, false), /Cannot confirm/);
  r.controllerPid = process.pid; await assert.rejects(checkRunDeletion(storage, r, false), /still be active/);
  const child = spawn(process.execPath, ['-e', 'process.exit(0)']); const closed = once(child, 'close'); await once(child, 'spawn'); r.controllerPid = child.pid; await closed;
  assert.equal(await checkRunDeletion(storage, r, false), await fs.realpath(r.directory));
  r.controllerPid = undefined; await save({ ...r, status: 'stopped' }); assert.ok(await checkRunDeletion(storage, r, false));
});
test('durable deletion markers survive stale history saves and exclude recovery', async t => {
  const storage = await temp(t), r = run(storage); await save(r);
  await rememberRunDeletion(storage, r.id); await rememberRunDeletion(storage, r.id);
  // Simulate a second window holding/writing metadata from before deletion.
  await writeRunMetadata(storage, r, JSON.stringify(r));
  assert.equal((await deletedRunIds(storage)).has(r.id), true);
  assert.deepEqual(await recoverRuns<HistoryRun>(storage, []), []);
  await assert.rejects(rememberRunDeletion(storage, '../workspace'), /Invalid/);
  await fs.rename(path.join(storage, 'runs'), path.join(storage, 'other-runs')); await fs.symlink(path.join(storage, 'other-runs'), path.join(storage, 'runs'));
  await assert.rejects(deleteRunFiles(storage, r, false), /symlink/);
});
