/** Run with VS Code's --extensionTestsPath, not the Node unit-test runner. */
import * as vscode from 'vscode';
import * as assert from 'node:assert/strict';
import * as fs from 'node:fs/promises';
export async function run() {
  const extension = vscode.extensions.getExtension('by-eureka.eureka-lean');
  assert.ok(extension, 'Extension is discovered from the installable manifest');
  await extension.activate();
  assert.ok(extension.isActive, 'Extension activates');
  const commands = await vscode.commands.getCommands(true);
  for (const command of ['setup', 'runFile', 'runSelection', 'runFiles', 'runProject', 'configureModel', 'openDashboard', 'openTrace', 'stop', 'checkSetup']) assert.ok(commands.includes(`eureka.${command}`), `Command ${command} is registered`);
  await vscode.commands.executeCommand('eureka.openDashboard');
  for (let n = 0; n < 100 && !vscode.window.tabGroups.all.flatMap(g => g.tabs).some(tab => tab.label === 'Eureka · Lean workflows'); n++) await new Promise(resolve => setTimeout(resolve, 50));
  assert.equal(vscode.window.tabGroups.all.flatMap(g => g.tabs).filter(tab => tab.label === 'Eureka · Lean workflows').length, 1, 'Dashboard opens');
  await vscode.commands.executeCommand('workbench.action.closeActiveEditor');
  if (process.env.EUREKA_SMOKE_RESULT) await fs.writeFile(process.env.EUREKA_SMOKE_RESULT, 'PASS: extension activation, commands, and webview dashboard\n');
}
