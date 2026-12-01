import * as vscode from 'vscode';
import { leanCodeMask, lemmaCandidates } from './declarations';
const pending = new WeakMap<vscode.TextDocument, { version: number; result: Promise<vscode.Range[]> }>();
const cached = new WeakMap<vscode.TextDocument, { version: number; at: number; ranges: vscode.Range[] }>();
/** Mathlib's `lemma` is a command macro omitted by Lean's document symbols.
 * Require a self-definition from the real Lean LSP and use its folding ranges
 * for the command body. No textual candidate alone becomes a runnable lens. */
export async function leanLemmaRanges(document: vscode.TextDocument, token: vscode.CancellationToken): Promise<vscode.Range[]> {
  let previous;
  while ((previous = pending.get(document))) {
    const ranges = await previous.result;
    if (pending.get(document) === previous) pending.delete(document);
    if (token.isCancellationRequested) return [];
    if (previous.version === document.version && ranges.length) return ranges;
  }
  const hit = cached.get(document);
  if (hit?.version === document.version && Date.now() - hit.at < 2000) return hit.ranges;
  const version = document.version, result = findLemmaRanges(document, token);
  const entry = { version, result }; pending.set(document, entry);
  try {
    const ranges = await result;
    if (!token.isCancellationRequested && version === document.version && ranges.length) cached.set(document, { version, at: Date.now(), ranges });
    return ranges;
  } finally { if (pending.get(document) === entry) pending.delete(document); }
}
async function findLemmaRanges(document: vscode.TextDocument, token: vscode.CancellationToken): Promise<vscode.Range[]> {
  if (document.languageId !== 'lean4') return [];
  const source = document.getText(); if (source.length > 2 * 1024 * 1024) return [];
  const candidates = lemmaCandidates(source).slice(0, 300); if (!candidates.length) return [];
  const version = document.version, lines = leanCodeMask(source).split('\n');
  const obsolete = () => token.isCancellationRequested || document.version !== version || document.isClosed;
  const folds = await vscode.commands.executeCommand<vscode.FoldingRange[]>('vscode.executeFoldingRangeProvider', document.uri) ?? [];
  if (obsolete()) return [];
  const ranges: vscode.Range[] = [];
  for (let i = 0; i < candidates.length && !obsolete(); i += 6) {
    await Promise.all(candidates.slice(i, i + 6).map(async c => {
      const locations = await vscode.commands.executeCommand<(vscode.Location | vscode.LocationLink)[]>('vscode.executeDefinitionProvider', document.uri, new vscode.Position(c.line, c.column + 1));
      if (obsolete()) return;
      const confirmed = locations?.some(l => {
        const uri = 'targetUri' in l ? l.targetUri : l.uri, range = 'targetUri' in l ? (l.targetSelectionRange ?? l.targetRange) : l.range;
        return uri.toString() === document.uri.toString() && range.start.line === c.line && range.start.character === c.column;
      });
      if (!confirmed) return;
      const fold = folds.filter(f => f.kind !== vscode.FoldingRangeKind.Comment && f.start <= c.line && f.end >= c.line && c.line - f.start < 30 && lines.slice(f.start, c.line).every(l => /^\s*(?:@\[[^\]]*\]\s*)*$/.test(l))).sort((a, b) => b.start - a.start || a.end - b.end)[0];
      if (!fold && !c.singleLine) return;
      const end = fold?.end ?? c.line;
      if (end < c.line || end >= document.lineCount) return;
      ranges.push(new vscode.Range(c.line, 0, end, document.lineAt(end).text.length));
    }));
  }
  return obsolete() ? [] : ranges.sort((a, b) => a.start.line - b.start.line);
}
