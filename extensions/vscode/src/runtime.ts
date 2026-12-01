import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import { RunSettings } from './invocation';
import { readBeneath } from './paths';

/** Profiles come only from host/user settings, never from candidate source. */
export function projectRuntime(settings: RunSettings, root: string | undefined, profiles: unknown): RunSettings {
  if (!root || !profiles || typeof profiles !== 'object' || !Object.hasOwn(profiles, root)) return settings;
  const profile = (profiles as Record<string, unknown>)[root] as { image?: unknown; packagesPath?: unknown } | undefined;
  if (!profile || typeof profile.image !== 'string' || !profile.image.trim() ||
      typeof profile.packagesPath !== 'string' || !path.isAbsolute(profile.packagesPath)) {
    throw new Error(`Invalid runtime profile for ${root}. Set image and an absolute packagesPath in the host's eureka.projectRuntimes setting.`);
  }
  return { ...settings, image: profile.image, packagesPath: profile.packagesPath };
}

/** Fast, actionable preflight; Rust remains responsible for exact revision and compiler validation. */
export async function projectPackages(root: string): Promise<string[]> {
  const manifest = JSON.parse((await readBeneath(root, 'lake-manifest.json', 4 * 1024 * 1024)).toString('utf8'));
  if (!Array.isArray(manifest.packages)) throw new Error('lake-manifest.json needs a packages array.');
  return manifest.packages.map((entry: { name?: unknown }) => {
    const name = entry?.name;
    if (typeof name !== 'string' || !name || name === '.' || name === '..' || /[\\/\x00-\x1f]/.test(name)) throw new Error('Invalid package name in lake-manifest.json.');
    return name;
  });
}

export async function checkProjectPackages(root: string, settings: RunSettings): Promise<void> {
  const directory = settings.packagesPath || path.join(settings.harnessPath, 'lean-packages-dev');
  const missing: string[] = [];
  for (const name of await projectPackages(root)) {
    if (!(await fs.stat(path.join(directory, name)).catch(() => undefined))?.isDirectory()) missing.push(name);
  }
  if (missing.length) throw new Error(`The runtime for ${root} is missing prepared packages: ${missing.join(', ')}. Selected image: ${settings.image}; packages: ${directory}. Configure this project's matching image and packagesPath in the host's eureka.projectRuntimes setting. The bundled setup only prepares its pinned Mathlib runtime.`);
}
