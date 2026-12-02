// VSIX targets identify the OS of the VS Code extension host.
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const { execFileSync } = require('node:child_process');
const root = path.resolve(__dirname, '..');
const manifest = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
const artifacts = [];
const platforms = process.argv.length === 2 ? ['linux', 'darwin'] : process.argv.slice(2);
if (!platforms.every(p => p === 'linux' || p === 'darwin')) throw new Error('Expected linux or darwin');
for (const target of platforms.flatMap(p => [p + '-x64', p + '-arm64'])) {
  const filename = `${manifest.name}-${manifest.version}-${target}.vsix`;
  execFileSync(process.execPath, [path.join(root, 'node_modules/@vscode/vsce/vsce'), 'package', '--target', target, '--out', filename, '--skip-license'], { cwd: root, stdio: 'inherit' });
  const sha256 = crypto.createHash('sha256').update(fs.readFileSync(path.join(root, filename))).digest('hex');
  artifacts.push({ target, filename, sha256 });
}
fs.writeFileSync(path.join(root, 'SHA256SUMS'), artifacts.map(a => `${a.sha256}  ${a.filename}\n`).join(''));
let sourceCommit = null, sourceDirty = null;
try {
  sourceCommit = execFileSync('git', ['rev-parse', 'HEAD'], { cwd: root, encoding: 'utf8' }).trim();
  sourceDirty = !!execFileSync('git', ['status', '--porcelain', '--', '.'], { cwd: root, encoding: 'utf8' }).trim();
} catch { /* A source archive may not contain Git metadata. */ }
fs.writeFileSync(path.join(root, 'build-info.json'), JSON.stringify({ repository: 'by-eureka/eureka', version: manifest.version, artifacts, sourceCommit, sourceDirty }, null, 2) + '\n');
