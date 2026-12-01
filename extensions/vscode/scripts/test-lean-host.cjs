// Opt-in integration against the real Lean extension and a prepared project.
const fs = require('node:fs/promises'), os = require('node:os'), path = require('node:path');
const { runTests } = require('@vscode/test-electron');
(async () => {
  const project = process.env.EUREKA_LEAN_PROJECT, fixture = process.env.EUREKA_LEAN_FIXTURE, lean = process.env.EUREKA_LEAN_EXTENSION;
  if (![project, fixture, lean].every(p => p && path.isAbsolute(p))) throw new Error('Set absolute EUREKA_LEAN_PROJECT, EUREKA_LEAN_FIXTURE (JSON), and EUREKA_LEAN_EXTENSION (installed extension directory).');
  const temporary = await fs.mkdtemp(path.join(os.tmpdir(), 'eureka-real-lean-'));
  const extensions = path.join(temporary, 'extensions'), result = path.join(temporary, 'result.json');
  await fs.mkdir(extensions); await fs.symlink(lean, path.join(extensions, 'leanprover.lean4'));
  try {
    await runTests({ version: '1.95.3', vscodeExecutablePath: process.env.EUREKA_VSCODE_EXECUTABLE || undefined,
      extensionDevelopmentPath: path.resolve(__dirname, '..'), extensionTestsPath: path.resolve(__dirname, '../dist/test/lean-host.js'),
      extensionTestsEnv: { EUREKA_LEAN_FIXTURE: fixture, EUREKA_LEAN_RESULT: result },
      launchArgs: [project, '--user-data-dir=' + path.join(temporary, 'profile'), '--extensions-dir=' + extensions, '--disable-workspace-trust', '--skip-welcome', '--skip-release-notes', '--disable-updates', '--disable-gpu', '--no-sandbox'],
    });
    await fs.access(result + '.pass'); console.log('PASS: real Lean CodeLens and Code Actions. Report: ' + result);
  } catch (error) { console.error(error); console.error('Logs retained at ' + temporary); process.exitCode = 1; }
})().catch(error => { console.error(error); process.exitCode = 1; });
