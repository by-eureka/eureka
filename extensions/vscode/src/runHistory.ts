import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import { randomUUID } from 'node:crypto';
import { readBeneath } from './paths';

export interface HistoryRun {
  id: string; directory: string; root?: string; files: string[]; workflow: string;
  started: number; status: string; prompt?: string; model?: string; title?: string;
  pinned?: boolean; controllerPid?: number; dockerContainer?: string;
}
export interface HistoryFilter { query: string; status: string; project: string; sort: string; page: number }
export const defaultHistoryFilter = (): HistoryFilter => ({ query: '', status: 'all', project: '', sort: 'newest', page: 0 });
const activeStatuses = new Set(['running', 'starting', 'stopping']);
const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const strings = (v: unknown): v is string[] => Array.isArray(v) && v.every(s => typeof s === 'string');
const record = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v);
/** Disk and globalState records may come from interrupted writes or old previews. */
export function validHistoryRun(v: unknown): v is HistoryRun {
  if (!record(v) || typeof v.id !== 'string' || typeof v.directory !== 'string' || !strings(v.files) || typeof v.workflow !== 'string' || typeof v.status !== 'string' || typeof v.started !== 'number' || !Number.isFinite(v.started)) return false;
  if (['root', 'prompt', 'model', 'title', 'traceFile', 'parentRun', 'dockerContainer'].some(k => v[k] !== undefined && typeof v[k] !== 'string')) return false;
  if (['pinned', 'dismissed'].some(k => v[k] !== undefined && typeof v[k] !== 'boolean')) return false;
  if (v.controllerPid !== undefined && (!Number.isSafeInteger(v.controllerPid) || (v.controllerPid as number) <= 0)) return false;
  if (v.newFiles !== undefined && !strings(v.newFiles)) return false;
  if (v.noteSources !== undefined && (!Array.isArray(v.noteSources) || !v.noteSources.every(s => record(s) && ['name', 'hash', 'output'].every(k => typeof s[k] === 'string')))) return false;
  if (v.accepted !== undefined && (!record(v.accepted) || !Object.values(v.accepted).every(s => typeof s === 'string'))) return false;
  if (v.receipts !== undefined && (!record(v.receipts) || !Object.values(v.receipts).every(r => record(r) && typeof r.status === 'string' && typeof r.capturedAt === 'number' && record(r.hashes) && Object.values(r.hashes).every(h => typeof h === 'string')))) return false;
  return true;
}
export function runTitle(run: HistoryRun): string {
  if (run.title) return run.title;
  const declaration = /^\s*(?:theorem|lemma|def)\s+([^\s(:]+)/m.exec(run.prompt ?? '')?.[1];
  if (declaration) return `${run.workflow} · ${declaration}`;
  const prompt = run.prompt?.split('\n')[0].trim();
  return (prompt || `${run.workflow} · ${run.files[0] ?? 'Saved trajectory'}`).slice(0, 120);
}
export function historyPage(runs: HistoryRun[], filter: HistoryFilter, active: Set<string>) {
  const projects = [...new Set([...runs.map(r => r.root), filter.project].filter((r): r is string => !!r))].sort().map(root => ({ root, label: path.basename(root) }));
  const query = filter.query.toLocaleLowerCase().split(/\s+/).filter(Boolean);
  const selected = runs.filter(r => {
    const running = active.has(r.id) || activeStatuses.has(r.status);
    const status = filter.status === 'all' || (filter.status === 'active' ? running : filter.status === 'pinned' ? !!r.pinned : filter.status === 'imported' ? !r.root : r.status === filter.status);
    const searchable = [runTitle(r), r.prompt, r.root, ...r.files, r.workflow, r.model, r.status].join(' ').toLocaleLowerCase();
    return status && (!filter.project || r.root === filter.project) && query.every(term => searchable.includes(term));
  }).sort((a, b) => Number(!!b.pinned) - Number(!!a.pinned) || (filter.sort === 'oldest' ? a.started - b.started : b.started - a.started) || a.id.localeCompare(b.id));
  const pages = Math.max(1, Math.ceil(selected.length / 50)), page = Math.min(filter.page, pages - 1);
  return { total: runs.length, matched: selected.length, pages, filter: { ...filter, page }, projects,
    items: selected.slice(page * 50, (page + 1) * 50).map(r => ({ id: r.id, title: runTitle(r), workflow: r.workflow, model: r.model,
      project: r.root ? path.basename(r.root) : 'Imported trace', root: r.root, files: r.files, started: r.started,
      status: r.status, pinned: !!r.pinned, active: active.has(r.id) || activeStatuses.has(r.status), imported: !r.root })) };
}

/** Only direct UUID children of this extension's own storage can be deleted. */
function managed(storage: string, run: HistoryRun) {
  return !!run.root && uuid.test(run.id) && path.resolve(run.directory) === path.join(path.resolve(storage), 'runs', run.id);
}
async function managedDirectory(storage: string, run: HistoryRun): Promise<string | undefined> {
  if (!managed(storage, run)) return undefined;
  const base = await fs.realpath(storage), parent = path.join(base, 'runs'), directory = path.join(parent, run.id);
  for (const p of [parent, directory]) {
    try { const stat = await fs.lstat(p); if (stat.isSymbolicLink() || !stat.isDirectory()) throw new Error('Saved run storage was replaced by a symlink or special file.'); }
    catch (e) { if ((e as NodeJS.ErrnoException).code === 'ENOENT') return undefined; throw e; }
  }
  return directory;
}
export async function checkRunDeletion(storage: string, run: HistoryRun, active: boolean): Promise<string | undefined> {
  if (active || activeStatuses.has(run.status)) throw new Error('Stop the run and wait for it to finish before deleting it.');
  const directory = await managedDirectory(storage, run);
  if (!directory) return undefined; // Imported/reference-only entries never authorize file deletion.
  if (run.status === 'controller unavailable') {
    let pid = run.controllerPid;
    try { const value = (await readBeneath(storage, `runs/${run.id}/pid`, 64)).toString().trim(); if (/^[1-9]\d*$/.test(value)) pid = Number(value); }
    catch (e) { if ((e as NodeJS.ErrnoException).code !== 'ENOENT') throw e; }
    if (Number.isSafeInteger(pid) && pid! > 0) {
      try { process.kill(pid!, 0); throw new Error('This run may still be active in another VS Code window. Wait for its controller to exit before deleting it.'); }
      catch (e) { if ((e as NodeJS.ErrnoException).code !== 'ESRCH') throw e; }
    } else {
      // A different window may be between writing initial metadata and spawning.
      // Missing PID is not evidence that its controller has stopped.
      let finished = false;
      try { const current = JSON.parse((await readBeneath(storage, `runs/${run.id}/run.json`, 4 * 1024 * 1024)).toString()); finished = validHistoryRun(current) && current.id === run.id && ['completed', 'unfinished', 'failed', 'stopped'].includes(current.status); } catch { /* Fail closed. */ }
      if (!finished) throw new Error('Cannot confirm that this detached run has stopped. Open its original VS Code window and stop it before deleting it.');
    }
  }
  return directory;
}
export async function deleteRunFiles(storage: string, run: HistoryRun, active: boolean) {
  const directory = await checkRunDeletion(storage, run, active);
  if (directory) await fs.rm(directory, { recursive: true, force: false });
}

/** Permanent per-ID markers prevent a stale second window resurrecting history. */
export async function deletedRunIds(storage: string): Promise<Set<string>> {
  const directory = path.join(storage, 'deleted-runs');
  try {
    const stat = await fs.lstat(directory); if (stat.isSymbolicLink() || !stat.isDirectory()) throw new Error('Deleted-run storage is not a regular directory.');
    return new Set((await fs.readdir(directory)).filter(id => uuid.test(id)));
  } catch (e) { if ((e as NodeJS.ErrnoException).code === 'ENOENT') return new Set(); throw e; }
}
export async function rememberRunDeletion(storage: string, id: string) {
  if (!uuid.test(id)) throw new Error('Invalid saved run identifier.');
  await fs.mkdir(path.join(storage, 'deleted-runs'), { recursive: true, mode: 0o700 });
  await deletedRunIds(storage); // Refuse redirected storage before writing.
  try { await fs.writeFile(path.join(storage, 'deleted-runs', id), '', { flag: 'wx', mode: 0o600 }); }
  catch (e) { if ((e as NodeJS.ErrnoException).code !== 'EEXIST') throw e; }
}

/** Recover runs that old previews dropped from their 100-entry history. */
export async function recoverRuns<T extends HistoryRun>(storage: string, known: T[]): Promise<T[]> {
  const parent = path.join(storage, 'runs'), ids = new Set([...known.map(r => r.id), ...await deletedRunIds(storage)]), recovered: T[] = [];
  let entries;
  try { if ((await fs.lstat(parent)).isSymbolicLink()) return []; entries = await fs.readdir(parent, { withFileTypes: true }); }
  catch (e) { if ((e as NodeJS.ErrnoException).code === 'ENOENT') return []; throw e; }
  for (const entry of entries) {
    if (!entry.isDirectory() || !uuid.test(entry.name) || ids.has(entry.name)) continue;
    try {
      const value = JSON.parse((await readBeneath(storage, `runs/${entry.name}/run.json`, 4 * 1024 * 1024)).toString('utf8')) as T;
      if (!validHistoryRun(value) || value.id !== entry.name || !managed(storage, value) || !path.isAbsolute(value.root!)) continue;
      recovered.push({ ...value, status: activeStatuses.has(value.status) ? 'controller unavailable' : value.status });
    } catch { /* Incomplete/corrupt metadata is not a trusted history entry. */ }
  }
  return recovered;
}
/** Keep recovery metadata current. Atomic replacement never follows a run.json symlink. */
export async function writeRunMetadata(storage: string, run: HistoryRun, json: string) {
  const directory = await managedDirectory(storage, run); if (!directory) return;
  const temporary = path.join(directory, `.run-${randomUUID()}.tmp`);
  try { await fs.writeFile(temporary, json, { mode: 0o600, flag: 'wx' }); await fs.rename(temporary, path.join(directory, 'run.json')); }
  finally { await fs.rm(temporary, { force: true }); }
}
