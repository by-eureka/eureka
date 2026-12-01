// Uses an isolated VS Code profile and workspace. No model or Docker calls.
const fs = require('node:fs/promises');
const os = require('node:os');
const path = require('node:path');
const { runTests } = require('@vscode/test-electron');
(async () => {
  const temporary = await fs.realpath(await fs.mkdtemp(path.join(os.tmpdir(), 'eureka-host-')));
  const workspace = path.join(temporary, 'workspace'), result = path.join(temporary, 'result.txt');
  await fs.mkdir(workspace);
  try {
    await runTests({
      version: '1.95.3',
      vscodeExecutablePath: process.env.EUREKA_VSCODE_EXECUTABLE || undefined,
      extensionDevelopmentPath: path.resolve(__dirname, '..'),
      extensionTestsPath: path.resolve(__dirname, '../dist/test/host.js'),
      extensionTestsEnv: { EUREKA_SMOKE_WORKSPACE: workspace, EUREKA_SMOKE_RESULT: result },
      launchArgs: [workspace, '--user-data-dir=' + path.join(temporary, 'profile'), '--extensions-dir=' + path.join(temporary, 'extensions'), '--disable-workspace-trust', '--skip-welcome', '--skip-release-notes', '--disable-updates', '--disable-gpu', '--no-sandbox'],
    });
    process.stdout.write(await fs.readFile(result, 'utf8'));
    await fs.rm(temporary, { recursive: true, force: true });
  } catch (error) {
    console.error(error); console.error('Isolated test logs retained at ' + temporary); process.exitCode = 1;
  }
})();
