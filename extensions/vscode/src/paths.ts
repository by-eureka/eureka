import * as fs from 'node:fs/promises';
import * as path from 'node:path';

export function relativeLeanPath(value: unknown): string {
  if (typeof value !== 'string' || !value.endsWith('.lean') || value.includes('\\') ||
      value.split('/').some(p => !p || p === '.' || p === '..' || p.startsWith('.') || /[\x00-\x1f«»]/.test(p)) ||
      path.posix.isAbsolute(value) || value.split('/').at(-1) === 'lakefile.lean') {
    throw new Error(`Invalid proof path: ${String(value)}`);
  }
  return value;
}
export function inside(root: string, file: string): boolean {
  const rel = path.relative(root, file);
  return rel !== '' && rel !== '..' && !rel.startsWith(`..${path.sep}`) && !path.isAbsolute(rel);
}
export async function containedFile(root: string, file: string): Promise<string> {
  const [base, real] = await Promise.all([fs.realpath(root), fs.realpath(file)]);
  if (!inside(base, real) || !(await fs.stat(real)).isFile()) throw new Error('Artifact is outside this run.');
  return real;
}
/** Pin each directory through /proc fd paths on Linux; never follow symlink components. */
export async function readBeneath(root: string, relative: string, maxBytes: number): Promise<Buffer> {
  const components = relative.split(path.sep);
  if (!components.length || components.some(p => !p || p === '.' || p === '..') || path.isAbsolute(relative)) throw new Error('Invalid relative source path.');
  const base = await fs.realpath(root), directories: fs.FileHandle[] = [];
  let handle: fs.FileHandle | undefined;
  try {
    let parent = base;
    if (process.platform === 'linux') {
      const dir = await fs.open(base, fs.constants.O_RDONLY | fs.constants.O_DIRECTORY | fs.constants.O_NOFOLLOW); directories.push(dir);
      parent = `/proc/self/fd/${dir.fd}`;
    }
    for (const component of components.slice(0, -1)) {
      const next = path.join(parent, component);
      if (process.platform === 'linux') {
        const dir = await fs.open(next, fs.constants.O_RDONLY | fs.constants.O_DIRECTORY | fs.constants.O_NOFOLLOW); directories.push(dir); parent = `/proc/self/fd/${dir.fd}`;
      } else {
        const stat = await fs.lstat(next); if (!stat.isDirectory() || stat.isSymbolicLink()) throw new Error('Symlink or non-directory source rejected.'); parent = next;
      }
    }
    // Darwin's O_NOFOLLOW_ANY (sys/fcntl.h) rejects a symlink in any component
    // during open itself, including a parent swapped after the directory checks.
    const noSymlinks = process.platform === 'darwin' ? 0x20000000 : fs.constants.O_NOFOLLOW;
    handle = await fs.open(path.join(parent, components.at(-1)!), noSymlinks | fs.constants.O_RDONLY | fs.constants.O_NONBLOCK);
    const before = await handle.stat();
    if (!before.isFile() || before.size > maxBytes) throw new Error('Source is not a bounded regular file.');
    const buffer = Buffer.alloc(Math.min(before.size + 1, maxBytes + 1));
    let length = 0;
    while (length < buffer.length) { const read = await handle.read(buffer, length, buffer.length - length, length); if (!read.bytesRead) break; length += read.bytesRead; }
    const after = await handle.stat();
    if (length > maxBytes || length !== before.size || after.size !== before.size || after.mtimeMs !== before.mtimeMs || after.ctimeMs !== before.ctimeMs) throw new Error('Source changed while being captured. Save it and retry.');
    return buffer.subarray(0, length);
  } finally { await handle?.close(); await Promise.all(directories.map(d => d.close())); }
}
export async function readArtifact(root: string, file: string, maxBytes = 16 * 1024 * 1024): Promise<string> {
  const base = await fs.realpath(root);
  const resolved = path.resolve(file), givenRoot = path.resolve(root);
  const relative = inside(givenRoot, resolved) ? path.relative(givenRoot, resolved) : inside(base, resolved) ? path.relative(base, resolved) : undefined;
  if (relative === undefined) throw new Error('Artifact is outside this run.');
  return (await readBeneath(base, relative, maxBytes)).toString('utf8');
}
export function moduleName(file: string): string {
  return relativeLeanPath(file).slice(0, -5).split('/').map(p => `«${p}»`).join('.');
}
/** Resolve an output beneath a trusted project, rejecting symlink parents and leaves. */
export async function sourceTarget(root: string, file: string, allowMissing = false): Promise<string> {
  relativeLeanPath(file);
  const base = await fs.realpath(root); let current = base;
  const parts = file.split('/');
  for (let i = 0; i < parts.length; i++) {
    current = path.join(current, parts[i]);
    try {
      const stat = await fs.lstat(current);
      if (stat.isSymbolicLink() || (i < parts.length - 1 ? !stat.isDirectory() : !stat.isFile())) throw new Error('Source path is a symlink or special file.');
    } catch (error) {
      if (allowMissing && (error as NodeJS.ErrnoException).code === 'ENOENT') return path.join(base, file);
      throw error;
    }
  }
  return current;
}
