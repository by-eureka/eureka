// Packaging works on macOS. Runtime packages target the Linux execution host.
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const { execFileSync } = require('node:child_process');
const root = path.resolve(__dirname, '..');
const manifest = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
const artifacts = [];
for (const target of ['linux-x64', 'linux-arm64']) {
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
