import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import { inside, moduleName, readBeneath, relativeLeanPath } from './paths';

export interface VerificationConfig {
  challenge_module: string;
  solution_module: string;
  theorem_names: string[];
  definition_names?: string[];
  permitted_axioms: string[];
  external_kernels?: Record<string, string[]>;
}
export interface ProjectSpec { files: string[]; verification: VerificationConfig; prepared: boolean }
const excluded = new Set(['.git', '.lake', '.beam', '.eureka', 'node_modules', 'target', 'runs', 'store', 'lean-packages', 'lean-packages-dev', '__pycache__']);
const maxFile = 4 * 1024 * 1024;

function names(value: unknown): value is string[] {
  return Array.isArray(value) && value.every(n => typeof n === 'string' && n.trim() && !/[\x00-\x1f]/.test(n));
}
export function validateVerification(value: unknown): VerificationConfig {
  const c = value as VerificationConfig;
  if (!c || !names(c.theorem_names) || !names(c.definition_names ?? []) || !names(c.permitted_axioms) ||
      !(c.theorem_names.length || c.definition_names?.length) ||
      ![c.challenge_module, c.solution_module].every(m => typeof m === 'string' && m.split('.').every(p => p && !/[\/\\\x00-\x1f]/.test(p))) ||
      c.challenge_module === c.solution_module) throw new Error('Invalid verification configuration: name every required theorem or definition and distinct challenge/solution modules.');
  return c;
}
export async function exists(file: string): Promise<boolean> {
  try { await fs.access(file); return true; } catch { return false; }
}
function proofFiles(value: unknown): string[] {
  if (!Array.isArray(value) || !value.length || value.length > 512 || value.some(f => typeof f !== 'string' || f.length > 1024) || value.join('').length > 65536) throw new Error('Configure 1–512 proof files, with at most 64 KiB of file names.');
  return value.map(relativeLeanPath);
}
export async function projectSpec(root: string, boundary = root): Promise<ProjectSpec | undefined> {
  if (root !== boundary && !inside(boundary, root)) throw new Error('Project configuration is outside the workspace.');
  const read = async (file: string) => JSON.parse((await readBeneath(boundary, path.join(path.relative(boundary, root), file), 256 * 1024)).toString('utf8'));
  if (await exists(path.join(root, '.eureka/project.json'))) {
    const c = await read('.eureka/project.json');
    return { files: proofFiles(c.proof_files), verification: validateVerification(c.verification), prepared: false };
  }
  if (await exists(path.join(root, 'config.json'))) {
    const config = await read('config.json');
    if (!config || typeof config !== 'object' || (!Object.hasOwn(config, 'challenge_module') && !Object.hasOwn(config, 'solution_module'))) return undefined;
    const verification = validateVerification(config);
    const files = await exists(path.join(root, 'proof-files.json')) ? await read('proof-files.json') : ['Proofs/Solution.lean'];
    return { files: proofFiles(files), verification, prepared: true };
  }
  return undefined;
}
export async function leanFiles(root: string): Promise<string[]> {
  const result: string[] = [];
  async function walk(dir: string) {
    for (const entry of await fs.readdir(dir, { withFileTypes: true })) {
      if (entry.name.startsWith('.') || excluded.has(entry.name)) continue;
      const file = path.join(dir, entry.name);
      if (entry.isDirectory()) await walk(file);
      else if (entry.isFile() && entry.name.endsWith('.lean') && entry.name !== 'lakefile.lean') result.push(path.relative(root, file).split(path.sep).join('/'));
    }
  }
  await walk(root);
  return result.sort();
}

/** Capture source and build inputs only. No caches, credentials, symlinks or run artifacts. */
export async function snapshotProject(root: string, destination: string, spec: ProjectSpec, files: string[], generated: Record<string, string> = {}): Promise<void> {
  files = files.map(relativeLeanPath);
  if (!files.length || new Set(files).size !== files.length || files.some(f => !spec.files.includes(f))) throw new Error('Choose distinct files from the configured proof scope.');
  const challengePath = spec.verification.challenge_module.replaceAll('.', '/') + '.lean';
  if (files.includes(challengePath)) throw new Error('The trusted challenge cannot be an editable proof file.');
  for (const name of ['lean-toolchain', 'lake-manifest.json']) {
    if (!(await exists(path.join(root, name)))) throw new Error(`Missing ${name}; open a prepared Lake project.`);
  }
  const toolchain = (await readBeneath(root, 'lean-toolchain', maxFile)).toString('utf8').trim();
  const minor = /(?:^|:)v?4\.(\d+)\./.exec(toolchain)?.[1];
  if (!minor || Number(minor) < 35) throw new Error(`This harness requires Lean 4.35+. Project selects ${toolchain}; its toolchain will not be changed.`);
  if (!spec.prepared && await exists(path.join(root, 'EurekaVSCode'))) throw new Error('EurekaVSCode is reserved for generated reference modules.');
  await fs.mkdir(destination, { recursive: true, mode: 0o700 });
  let total = 0;
  async function walk(dir: string) {
    for (const entry of await fs.readdir(dir, { withFileTypes: true })) {
      if (entry.name.startsWith('.') || excluded.has(entry.name)) continue;
      const source = path.join(dir, entry.name), rel = path.relative(root, source);
      if (entry.isDirectory()) { await walk(source); continue; }
      const selected = entry.name.endsWith('.lean') || (dir === root && ['lean-toolchain', 'lakefile.toml', 'lake-manifest.json'].includes(entry.name));
      if (!selected) continue;
      if (!entry.isFile()) throw new Error(`Symlink or special source rejected: ${rel}`);
      const bytes = await readBeneath(root, rel, maxFile);
      if ((total += bytes.length) > 64 * 1024 * 1024) throw new Error(`Project snapshot exceeds source limits at ${rel}.`);
      const dest = path.join(destination, rel);
      await fs.mkdir(path.dirname(dest), { recursive: true, mode: 0o700 });
      await fs.writeFile(dest, bytes, { mode: 0o600, flag: 'wx' });
    }
  }
  await walk(root);
  for (const [file, text] of Object.entries(generated)) {
    relativeLeanPath(file);
    if (!files.includes(file)) throw new Error('Generated source is outside the editable scope.');
    const dest = path.join(destination, file);
    await fs.mkdir(path.dirname(dest), { recursive: true, mode: 0o700 });
    await fs.writeFile(dest, text, { mode: 0o600, flag: 'wx' });
  }
  for (const file of files) {
    if (!(await exists(path.join(destination, file)))) throw new Error(`Missing source: ${file}`);
  }
  if (!spec.prepared) {
    const toml = path.join(destination, 'lakefile.toml');
    const lake = await exists(toml) ? toml : path.join(destination, 'lakefile.lean');
    if (!(await exists(lake))) throw new Error('Missing lakefile.toml or lakefile.lean.');
    const source = await fs.readFile(lake, 'utf8');
    // Module paths must correspond to paths from the Lake project root.
    if (/\bsrcDir\s*(?:=|:=)/.test(source)) throw new Error('Automatic setup currently supports root-layout Lake projects. Prepare an explicit Eureka template for a custom srcDir.');
    await fs.appendFile(lake, lake === toml ? '\n[[lean_lib]]\nname = "EurekaVSCode"\n' : '\nlean_lib EurekaVSCode\n');
    await fs.mkdir(path.join(destination, 'EurekaVSCode'), { mode: 0o700 });
    // Keep every configured obligation visible even when only one proof file is editable.
    const imports = spec.files.map(f => `import ${moduleName(f)}\n`).join('');
    await fs.writeFile(path.join(destination, 'EurekaVSCode/Challenge.lean'), imports, { mode: 0o600 });
    await fs.writeFile(path.join(destination, 'EurekaVSCode/Solution.lean'), imports, { mode: 0o600 });
  } else {
    for (const module of [spec.verification.challenge_module, spec.verification.solution_module]) {
      if (!(await exists(path.join(destination, module.replaceAll('.', '/') + '.lean')))) throw new Error(`Missing module ${module}.`);
    }
  }
  await fs.writeFile(path.join(destination, 'config.json'), JSON.stringify(spec.verification, null, 2) + '\n', { mode: 0o600 });
  await fs.writeFile(path.join(destination, 'proof-files.json'), JSON.stringify(files, null, 2) + '\n', { mode: 0o600 });
}
