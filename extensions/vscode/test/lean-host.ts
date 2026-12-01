/** Real Lean extension integration; never registers mock language providers. */
import * as vscode from 'vscode';
import * as fs from 'node:fs/promises';
import * as assert from 'node:assert/strict';
export async function run() {
  const fixture = JSON.parse(await fs.readFile(process.env.EUREKA_LEAN_FIXTURE!, 'utf8')) as { file: string; declarations: string[]; lemmas?: string[]; label: string };
  const lean = vscode.extensions.getExtension('leanprover.lean4'); assert.ok(lean, 'Install the real Lean extension in this isolated host');
  await lean.activate(); await vscode.extensions.getExtension('by-eureka.eureka-lean')!.activate();
  const doc = await vscode.workspace.openTextDocument(fixture.file); await vscode.window.showTextDocument(doc, { preview: false });
  assert.equal(doc.languageId, 'lean4');
  const deadline = Date.now() + 180000; let symbols: vscode.DocumentSymbol[] = [], flattened: vscode.DocumentSymbol[] = [];
  while (Date.now() < deadline) {
    symbols = await vscode.commands.executeCommand<vscode.DocumentSymbol[]>('vscode.executeDocumentSymbolProvider', doc.uri) ?? [];
    flattened = []; const visit = (s: vscode.DocumentSymbol) => { flattened.push(s); s.children?.forEach(visit); }; symbols.forEach(visit);
    if (fixture.declarations.every(name => flattened.some(s => s.name.includes(name)))) break;
    await new Promise(resolve => setTimeout(resolve, 500));
  }
  const lenses = await vscode.commands.executeCommand<vscode.CodeLens[]>('vscode.executeCodeLensProvider', doc.uri, 100) ?? [];
  const eureka = lenses.filter(l => l.command?.command === 'eureka.runAtSelection');
  const diagnostics = vscode.languages.getDiagnostics(doc.uri).map(d => ({ message: d.message, severity: d.severity }));
  const report = { label: fixture.label, leanExtension: lean.packageJSON.version, language: doc.languageId,
    symbols: flattened.map(s => ({ name: s.name, kind: s.kind, start: s.range.start.line, end: s.range.end.line })),
    lenses: eureka.map(l => ({ title: l.command!.title, line: l.range.start.line, range: l.command!.arguments?.[1] })), diagnostics };
  await fs.writeFile(process.env.EUREKA_LEAN_RESULT!, JSON.stringify(report, null, 2));
  for (const name of fixture.declarations) {
    const s = flattened.find(s => s.name.includes(name)); assert.ok(s, `Lean reports declaration ${name}`);
    assert.equal(eureka.filter(l => l.range.start.line === s.range.start.line).length, 3, `Three Eureka actions on ${name} (Lean symbol kind ${s.kind})`);
    const actions = await vscode.commands.executeCommand<vscode.CodeAction[]>('vscode.executeCodeActionProvider', doc.uri, s.range);
    assert.equal(actions?.filter(a => a.command?.command === 'eureka.runAtSelection').length, 3);
  }
  for (const name of fixture.lemmas ?? []) {
    const line = doc.getText().split('\n').findIndex(l => new RegExp(`\\blemma +${name}\\b`).test(l));
    assert.ok(line >= 0, `Fixture contains lemma ${name}`);
    assert.equal(eureka.filter(l => l.range.start.line === line).length, 3, `Real Lean confirms CodeLens on macro lemma ${name}`);
  }
  assert.ok(!diagnostics.some(d => d.severity === vscode.DiagnosticSeverity.Error), 'Real package elaborates without Lean errors');
  await fs.writeFile(process.env.EUREKA_LEAN_RESULT! + '.pass', 'PASS\n');
}
