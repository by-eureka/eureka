import * as path from 'node:path';

export interface RuntimeLock { harnessRevision: string; rustToolchain: string; leanToolchain: string; packages: { name: string; type: string; rev?: string }[] }
export function installProfile(storage: string, lock: RuntimeLock, core = false) {
  if (!/^[a-f0-9]{40}$/.test(lock.harnessRevision) || !/^\d+\.\d+\.\d+$/.test(lock.rustToolchain) || !/^leanprover\/lean4:v4\.\d+\.\d+(?:-rc\d+)?$/.test(lock.leanToolchain)) throw new Error('Invalid bundled runtime lock.');
  const root = path.join(storage, 'runtimes', lock.harnessRevision + (core ? '-core' : ''));
  return { root, source: path.join(root, 'source'), packages: path.join(root, 'packages'), image: `eureka-vscode:${lock.harnessRevision.slice(0, 12)}${core ? '-core' : ''}` };
}
export function compatibleProject(lock: RuntimeLock, toolchain: string, manifest: { packages?: { name: string; type: string; rev?: string }[] }): string | undefined {
  if (toolchain.trim() !== lock.leanToolchain) return `This project selects ${toolchain.trim()}. Automatic setup currently provides ${lock.leanToolchain}; choose an existing matching runtime.`;
  if (!Array.isArray(manifest.packages)) return 'The project needs a valid lake-manifest.json.';
  for (const pkg of manifest.packages) {
    const available = lock.packages.find(p => p.name === pkg.name);
    if (pkg.type !== 'git' || !available || available.type !== pkg.type || available.rev !== pkg.rev) return `Dependency ${pkg.name} needs a different prepared runtime. Choose an existing matching runtime; project pins will be preserved.`;
  }
}
export function setupPlatform(platform: NodeJS.Platform) {
  return {
    supported: platform === 'linux' || platform === 'darwin',
    title: platform === 'linux' ? 'Local Linux runtime' : platform === 'darwin' ? 'Local macOS runtime with Docker Desktop' : 'Eureka requires macOS or VS Code running on Linux. Install the extension on your Linux machine; the harness and Docker run there locally.',
  };
}
