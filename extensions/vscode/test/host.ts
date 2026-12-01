/** Run with VS Code's --extensionTestsPath, not the Node unit-test runner. */
import * as vscode from 'vscode';
import * as assert from 'node:assert/strict';
import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import { activate, deactivate } from '../src/extension';
import { randomUUID } from 'node:crypto';
import { rememberRunDeletion } from '../src/runHistory';
import { candidateReceipt } from '../src/candidate';
export async function run() {
  const extension = vscode.extensions.getExtension('by-eureka.eureka-lean');
  assert.ok(extension, 'Extension is discovered from the installable manifest');
  await extension.activate();
  assert.ok(extension.isActive, 'Extension activates');
  const commands = await vscode.commands.getCommands(true);
  for (const command of ['setup', 'runFile', 'runSelection', 'runFiles', 'runProject', 'configureModel', 'openDashboard', 'openTrace', 'stop', 'checkSetup', 'openAssistant', 'openHome', 'openProofFile', 'browseRuns', 'switchRun', 'deleteRuns', 'newTask', 'reviewChanges', 'applyReviewedChanges', 'undoReviewedChanges', 'discardReviewedChanges', 'openFullComparison', 'runFolder', 'showFindings']) assert.ok(commands.includes(`eureka.${command}`), `Command ${command} is registered`);
  await vscode.commands.executeCommand('eureka.openAssistant');
  await vscode.commands.executeCommand('eureka.openHome');
  await vscode.commands.executeCommand('eureka.browseRuns');
  await vscode.commands.executeCommand('eureka.openDashboard');
  for (let n = 0; n < 100 && !vscode.window.tabGroups.all.flatMap(g => g.tabs).some(tab => tab.label === 'Eureka · Lean workflows'); n++) await new Promise(resolve => setTimeout(resolve, 50));
  assert.equal(vscode.window.tabGroups.all.flatMap(g => g.tabs).filter(tab => tab.label === 'Eureka · Lean workflows').length, 1, 'Dashboard opens');
  if (process.env.EUREKA_SMOKE_WORKSPACE) await reviewLifecycle(extension.extensionUri, process.env.EUREKA_SMOKE_WORKSPACE);
  if (process.env.EUREKA_SMOKE_RESULT) await fs.writeFile(process.env.EUREKA_SMOKE_RESULT, 'PASS: activation, native sidebar, commands, code actions/lenses, plaintext review, accept/save, undo, discard, save-participant protection, path replacement, and newer-edit protection\n');
}
async function reviewLifecycle(extensionUri: vscode.Uri, root: string) {
  assert.equal(vscode.workspace.workspaceFolders?.[0].uri.fsPath, root, 'Only the isolated test workspace may be mutated');
  const before = 'theorem demo : True := by\n  sorry\n';
  const after = 'theorem demo : True := by\n  trivial\n';
  const original = path.join(root, 'Demo.lean'), directory = path.join(root, '.test-run');
  await fs.mkdir(path.join(directory, 'template'), { recursive: true });
  await fs.writeFile(original, before); await fs.writeFile(path.join(directory, 'template/Demo.lean'), before);
  await fs.writeFile(path.join(directory, 'candidate.lean'), after);
  await fs.writeFile(path.join(directory, 'trace.jsonl'), [
    { event: 'attempt_start', attempt: 'attempt-000001', role: 'Lead', label: 'Test proof' },
    { event: 'attempt_end', attempt: 'attempt-000001', status: 'verified', candidate: path.join(directory, 'candidate.lean') },
  ].map(e => JSON.stringify({ ts_ms: Date.now(), ...e })).join('\n') + '\n');
  // Seed history through an in-memory ExtensionContext; every editor, document,
  // diff, command and save operation below uses the actual VS Code host APIs.
  await deactivate();
  const storage = new Map<string, unknown>([['runs', [{ id: 'host-test', directory, root, files: ['Demo.lean'], workflow: 'autoprove', started: Date.now(), status: 'completed', receipts: { 'attempt-000001': candidateReceipt('verified', [{ file: 'Demo.lean', text: after }]) } }]]]);
  const subscriptions: vscode.Disposable[] = [], secretChange = new vscode.EventEmitter<vscode.SecretStorageChangeEvent>();
  const context = { extensionUri, subscriptions, globalStorageUri: vscode.Uri.file(directory),
    globalState: { get: (key: string, fallback: unknown) => storage.get(key) ?? fallback, update: async (key: string, value: unknown) => { storage.set(key, value); }, keys: () => [...storage.keys()], setKeysForSync() {} },
    secrets: { onDidChange: secretChange.event, get: async () => undefined, store: async () => {}, delete: async () => {} },
  } as unknown as vscode.ExtensionContext;
  activate(context);
  try {
    const nested = path.join(root, 'datasets/stochbench/q38');
    await fs.mkdir(path.join(nested, '.eureka'), { recursive: true }); await fs.mkdir(path.join(nested, 'Proofs'));
    await fs.writeFile(path.join(nested, 'lean-toolchain'), 'leanprover/lean4:v4.35.0');
    await fs.writeFile(path.join(nested, 'Proofs/Solution.lean'), before);
    await fs.writeFile(path.join(nested, '.eureka/project.json'), JSON.stringify({ proof_files: ['Proofs/Solution.lean'], verification: { challenge_module: 'Challenge', solution_module: 'Solution', theorem_names: ['demo'], permitted_axioms: [] } }));
    const configs = await vscode.workspace.findFiles('**/{.eureka/project.json,config.json}', '**/{.git,.lake,node_modules,target,runs,store}/**', 200);
    assert.ok(configs.some(uri => uri.fsPath === path.join(nested, '.eureka/project.json')), 'Project picker discovers nested hidden Eureka configurations');
    await vscode.commands.executeCommand('eureka.openProofFile', nested, 'Proofs/Solution.lean');
    assert.equal(vscode.window.activeTextEditor?.document.uri.fsPath, path.join(nested, 'Proofs/Solution.lean'), 'Configured proof file navigation opens the nested project');
    await vscode.commands.executeCommand('eureka.openProofFile', nested, '../Demo.lean');
    assert.equal(vscode.window.activeTextEditor?.document.uri.fsPath, path.join(nested, 'Proofs/Solution.lean'), 'Picker refuses files outside configured scope');
    let doc = await vscode.workspace.openTextDocument(original); await vscode.window.showTextDocument(doc, { preview: false });
    const range = new vscode.Range(0, 0, 1, 7);
    const provider = vscode.languages.registerDocumentSymbolProvider({ scheme: 'file', pattern: '**/*.lean' }, { provideDocumentSymbols: () => [new vscode.DocumentSymbol('demo', 'True', vscode.SymbolKind.Function, range, new vscode.Range(0, 8, 0, 12))] });
    try {
      const lenses = await vscode.commands.executeCommand<vscode.CodeLens[]>('vscode.executeCodeLensProvider', doc.uri);
      assert.equal(lenses?.filter(l => l.command?.command === 'eureka.runAtSelection').length, 3, 'Declaration actions use document symbols');
      const actions = await vscode.commands.executeCommand<vscode.CodeAction[]>('vscode.executeCodeActionProvider', doc.uri, range);
      assert.equal(actions?.filter(a => a.command?.command === 'eureka.runAtSelection').length, 3, 'Native Lean code actions are available');
    } finally { provider.dispose(); }
    await vscode.commands.executeCommand('eureka.reviewChanges');
    assert.equal(await fs.readFile(original, 'utf8'), before, 'Review preserves source');
    assert.ok(!vscode.workspace.textDocuments.some(d => d.uri.fsPath === path.join(directory, 'candidate.lean')), 'Review never opens a real candidate Lean URI');
    await vscode.commands.executeCommand('eureka.openFullComparison');
    const snapshots = vscode.workspace.textDocuments.filter(d => d.uri.scheme === 'eureka-record');
    assert.equal(snapshots.length, 2); assert.ok(snapshots.every(d => d.languageId === 'plaintext' && d.fileName.endsWith('.txt')), 'Both native diff sides are plaintext');
    await vscode.commands.executeCommand('eureka.applyReviewedChanges');
    doc = await vscode.workspace.openTextDocument(original);
    assert.equal(await fs.readFile(original, 'utf8'), after, 'Accept persists source'); assert.equal(doc.isDirty, false);
    await vscode.commands.executeCommand('eureka.undoReviewedChanges');
    assert.equal(await fs.readFile(original, 'utf8'), before, 'Undo restores and saves original source');
    await vscode.commands.executeCommand('eureka.applyReviewedChanges');
    doc = await vscode.workspace.openTextDocument(original);
    assert.equal(doc.getText(), after, 'Accept works again after undo');
    const newer = after + '-- newer user edit\n', edit = new vscode.WorkspaceEdit(); edit.insert(doc.uri, doc.positionAt(doc.getText().length), '-- newer user edit\n');
    assert.ok(await vscode.workspace.applyEdit(edit));
    await vscode.commands.executeCommand('eureka.undoReviewedChanges');
    assert.equal(doc.getText(), newer, 'Undo preserves newer user edits');
    const restore = new vscode.WorkspaceEdit(); restore.replace(doc.uri, new vscode.Range(doc.positionAt(0), doc.positionAt(doc.getText().length)), before); assert.ok(await vscode.workspace.applyEdit(restore)); await doc.save();
    assert.equal(await fs.readFile(original, 'utf8'), before);
    // Save participants may change the accepted content. Never adopt their
    // changes as an automatic-undo baseline that could erase newer work.
    await deactivate(); activate(context);
    await vscode.commands.executeCommand('eureka.reviewChanges');
    const participant = vscode.workspace.onWillSaveTextDocument(e => {
      if (e.document.uri.fsPath === original) e.waitUntil(new Promise(resolve => setTimeout(() => resolve([vscode.TextEdit.insert(e.document.positionAt(e.document.getText().length), '-- save participant edit\n')]), 30)));
    });
    try { await vscode.commands.executeCommand('eureka.applyReviewedChanges'); } finally { participant.dispose(); }
    doc = await vscode.workspace.openTextDocument(original);
    const saved = doc.getText(); assert.equal(saved, after + '-- save participant edit\n');
    await vscode.commands.executeCommand('eureka.undoReviewedChanges'); assert.equal(doc.getText(), saved, 'Undo preserves save participant changes');
    const reset = new vscode.WorkspaceEdit(); reset.replace(doc.uri, new vscode.Range(doc.positionAt(0), doc.positionAt(doc.getText().length)), before); await vscode.workspace.applyEdit(reset); await doc.save();
    // A replaced path must not redirect Undo's save outside the project.
    await deactivate(); activate(context);
    await vscode.commands.executeCommand('eureka.reviewChanges'); await vscode.commands.executeCommand('eureka.applyReviewedChanges');
    const outside = path.join(path.dirname(root), 'eureka-native-outside.lean'), backup = original + '.backup';
    await fs.writeFile(outside, after); await fs.rename(original, backup); await fs.symlink(outside, original);
    try {
      await vscode.commands.executeCommand('eureka.undoReviewedChanges');
      assert.equal(await fs.readFile(outside, 'utf8'), after, 'Undo refuses a replaced source path');
    } finally { await fs.unlink(original); await fs.rename(backup, original); await fs.unlink(outside); }
    // Discard dismisses a proposal while preserving workspace source.
    await deactivate(); activate(context);
    const finalReset = new vscode.WorkspaceEdit(); finalReset.replace(doc.uri, new vscode.Range(doc.positionAt(0), doc.positionAt(doc.getText().length)), before); await vscode.workspace.applyEdit(finalReset); await doc.save();
    await vscode.commands.executeCommand('eureka.reviewChanges'); await vscode.commands.executeCommand('eureka.discardReviewedChanges');
    assert.equal(await fs.readFile(original, 'utf8'), before, 'Discard preserves source');
    assert.equal((storage.get('runs') as { dismissed?: boolean }[])[0].dismissed, true, 'Discard is recorded in task history');
    // New modules from notes remain absent until accepted and Undo removes only
    // the unmodified files created by this review.
    await deactivate();
    const generated = 'Demo/Notes/NewModule.lean';
    const noteRun = { id: 'notes-test', directory, root, files: [generated], newFiles: [generated], workflow: 'autoformalize', noteSources: [{ name: 'notes.md', hash: 'test', output: generated }], started: Date.now(), status: 'completed', receipts: { 'attempt-000001': candidateReceipt('reported', [{ file: generated, text: after }]) } };
    storage.set('runs', [noteRun]); activate(context);
    await vscode.commands.executeCommand('eureka.reviewChanges');
    assert.equal(await fs.stat(path.join(root, generated)).catch(() => null), null, 'New module is absent during review');
    await vscode.commands.executeCommand('eureka.applyReviewedChanges');
    assert.equal(await fs.readFile(path.join(root, generated), 'utf8'), after, 'Accept creates and saves new module');
    await vscode.commands.executeCommand('eureka.undoReviewedChanges');
    assert.equal(await fs.stat(path.join(root, generated)).catch(() => null), null, 'Undo removes only the accepted new module');
    await fs.writeFile(path.join(root, generated), '-- newly created user file\n');
    await vscode.commands.executeCommand('eureka.applyReviewedChanges');
    assert.equal(await fs.readFile(path.join(root, generated), 'utf8'), '-- newly created user file\n', 'A new user file cannot be overwritten by an old review');
    // Multi-note acceptance is one workspace edit. Reject redirected parents
    // before creating either file, then exercise creation and newer-edit Undo.
    await deactivate();
    const batchFiles = ['Batch/One.lean', 'Batch/Two.lean'], batchCandidate = path.join(directory, 'batch');
    await fs.mkdir(path.join(batchCandidate, 'Batch'), { recursive: true });
    for (const file of batchFiles) await fs.writeFile(path.join(batchCandidate, file), after);
    await fs.writeFile(path.join(directory, 'trace.jsonl'), [
      { event: 'attempt_start', attempt: 'attempt-000001', role: 'Lead', label: 'Notes batch' },
      { event: 'attempt_end', attempt: 'attempt-000001', status: 'reported', candidate: batchCandidate },
    ].map(e => JSON.stringify({ ts_ms: Date.now(), ...e })).join('\n') + '\n');
    storage.set('runs', [{ ...noteRun, id: 'batch-test', files: batchFiles, newFiles: batchFiles, receipts: { 'attempt-000001': candidateReceipt('reported', batchFiles.map(file => ({ file, text: after }))) } }]);
    activate(context); await vscode.commands.executeCommand('eureka.reviewChanges');
    const outsideDir = path.join(path.dirname(root), 'outside-notes'); await fs.mkdir(outsideDir);
    await fs.symlink(outsideDir, path.join(root, 'Batch'));
    try {
      await vscode.commands.executeCommand('eureka.applyReviewedChanges');
      assert.deepEqual(await fs.readdir(outsideDir), [], 'Accept refuses a new symlink parent for the whole batch');
    } finally { await fs.unlink(path.join(root, 'Batch')); }
    await vscode.commands.executeCommand('eureka.applyReviewedChanges');
    for (const file of batchFiles) assert.equal(await fs.readFile(path.join(root, file), 'utf8'), after, 'Batch acceptance creates each module');
    const edited = await vscode.workspace.openTextDocument(path.join(root, batchFiles[1]));
    const newerEdit = new vscode.WorkspaceEdit(); newerEdit.insert(edited.uri, edited.positionAt(edited.getText().length), '-- user edit\n');
    await vscode.workspace.applyEdit(newerEdit); await edited.save();
    await vscode.commands.executeCommand('eureka.undoReviewedChanges');
    assert.equal(await fs.readFile(path.join(root, batchFiles[0]), 'utf8'), after, 'Batch Undo aborts before deleting any file when another changed');
    assert.equal(await fs.readFile(path.join(root, batchFiles[1]), 'utf8'), after + '-- user edit\n', 'Batch Undo preserves newer source');
    const resetBatch = new vscode.WorkspaceEdit(); resetBatch.replace(edited.uri, new vscode.Range(edited.positionAt(0), edited.positionAt(edited.getText().length)), after);
    await vscode.workspace.applyEdit(resetBatch); await edited.save(); await vscode.commands.executeCommand('eureka.undoReviewedChanges');
    for (const file of batchFiles) assert.equal(await fs.stat(path.join(root, file)).catch(() => null), null, 'Unmodified batch can be undone');
    await deactivate();
    const history = Array.from({ length: 150 }, (_, i) => ({ ...noteRun, id: randomUUID(), started: i }));
    storage.set('runs', history); activate(context); await deactivate();
    assert.equal((storage.get('runs') as unknown[]).length, 150, 'Saving history retains entries beyond the old 100-run cutoff');
    await rememberRunDeletion(directory, history[0].id);
    storage.set('runs', history); activate(context); await deactivate();
    assert.equal((storage.get('runs') as unknown[]).length, 149, 'A stale window history cannot resurrect a deleted run');
  } finally { await deactivate(); secretChange.dispose(); }
}
