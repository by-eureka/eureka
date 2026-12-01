import { diffLines } from 'diff';
import { CandidateSource, sourceHash } from './candidate';

export type ReviewStatus = 'pending' | 'accepted' | 'unsaved' | 'conflict' | 'unchanged';
export interface DiffRow { kind: 'context' | 'add' | 'remove' | 'gap'; text: string; oldLine?: number; newLine?: number; omitted?: number }
export interface ReviewFile extends CandidateSource {
  original: string; before: string; baseline: string; status: ReviewStatus; acceptedHere?: boolean; isNew?: boolean;
  added: number; removed: number; rows: DiffRow[]; truncated: boolean;
}
export interface ReviewSession {
  id: string; runId: string; agentId: string; agentLabel: string; verified: boolean;
  files: ReviewFile[]; selectedFile: string; busy: boolean; error?: string;
}
export function reviewStatus(before: string, after: string, baseline: string, dirty = false): ReviewStatus {
  if (before === after) return dirty ? 'unsaved' : before === baseline ? 'unchanged' : 'accepted';
  return before === baseline ? 'pending' : 'conflict';
}
export function unchangedSinceReview(current: string, file: ReviewFile): boolean {
  return sourceHash(current) === sourceHash(file.before);
}
/** A bounded line preview. Full snapshots remain available in the native plain-text diff. */
export function reviewDiff(before: string, after: string): Pick<ReviewFile, 'added' | 'removed' | 'rows' | 'truncated'> {
  const changes = diffLines(before, after, { timeout: 100, maxEditLength: 4000 });
  const rows: DiffRow[] = [];
  let oldLine = 1, newLine = 1, added = 0, removed = 0, truncated = false;
  const addRow = (row: DiffRow) => {
    if (rows.length >= 800) { truncated = true; return; }
    if (row.text.length > 2000) truncated = true;
    rows.push({ ...row, text: row.text.slice(0, 2000) });
  };
  if (!changes) return { added: 0, removed: 0, rows: [{ kind: 'gap', text: 'This change is too large for the inline preview. Open the full read-only comparison.' }], truncated: true };
  for (let index = 0; index < changes.length; index++) {
    const change = changes[index];
    const lines = change.value.split('\n'); if (lines.at(-1) === '') lines.pop();
    if (change.added || change.removed) {
      if (change.added) added += lines.length; else removed += lines.length;
      for (const text of lines) addRow({ kind: change.added ? 'add' : 'remove', text, oldLine: change.removed ? oldLine++ : undefined, newLine: change.added ? newLine++ : undefined });
    } else if (lines.length > 8) {
      const leading = index === 0 ? 0 : 3, trailing = index === changes.length - 1 ? 0 : 3;
      for (let n = 0; n < leading; n++) addRow({ kind: 'context', text: lines[n], oldLine: oldLine++, newLine: newLine++ });
      const omitted = lines.length - leading - trailing;
      addRow({ kind: 'gap', text: `${omitted} unchanged lines`, omitted }); oldLine += omitted; newLine += omitted;
      for (let n = lines.length - trailing; n < lines.length; n++) addRow({ kind: 'context', text: lines[n], oldLine: oldLine++, newLine: newLine++ });
    } else for (const text of lines) addRow({ kind: 'context', text, oldLine: oldLine++, newLine: newLine++ });
  }
  return { rows, added, removed, truncated };
}
export function publicReview(session: ReviewSession) {
  const selected = session.files.find(f => f.file === session.selectedFile) ?? session.files[0];
  return {
    id: session.id, runId: session.runId, agentId: session.agentId, agentLabel: session.agentLabel,
    verified: session.verified, busy: session.busy, error: session.error, selectedFile: selected?.file,
    files: session.files.map(({ file, added, removed, status, acceptedHere, truncated }) => ({ file, added, removed, status, acceptedHere, truncated })),
    selected: selected && { file: selected.file, added: selected.added, removed: selected.removed, status: selected.status, rows: selected.rows, truncated: selected.truncated },
  };
}
