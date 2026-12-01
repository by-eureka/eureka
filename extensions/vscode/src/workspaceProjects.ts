import * as path from 'node:path';
import * as fs from 'node:fs/promises';
import { inside, readBeneath } from './paths';
import { exists, projectSpec } from './project';

export interface WorkspaceProject {
  root: string; name: string; files: string[]; toolchain?: string;
}
/** Resolve the nearest Lake project, including projects nested under a workspace. */
export async function lakeProjectRoot(file: string, workspace: string): Promise<string | undefined> {
  if (file !== workspace && !inside(workspace, file)) return undefined;
  if (!await canonicalWorkspaceContains(file, workspace)) return undefined;
  let dir = (await fs.stat(file)).isDirectory() ? file : path.dirname(file);
  while (dir === workspace || inside(workspace, dir)) {
    if (await exists(path.join(dir, 'lean-toolchain'))) return await canonicalWorkspaceContains(dir, workspace) ? dir : undefined;
    const parent = path.dirname(dir); if (parent === dir) break; dir = parent;
  }
  return undefined;
}
export async function canonicalWorkspaceContains(file: string, workspace: string): Promise<boolean> {
  const [base, real] = await Promise.all([fs.realpath(workspace), fs.realpath(file)]);
  return base === real || inside(base, real);
}
export async function workspaceProject(root: string, boundary = root): Promise<WorkspaceProject | undefined> {
  if (!await canonicalWorkspaceContains(root, boundary)) return undefined;
  if (!await exists(path.join(root, 'lean-toolchain'))) return undefined;
  const spec = await projectSpec(root, boundary); if (!spec) return undefined;
  const toolchain = (await readBeneath(boundary, path.join(path.relative(boundary, root), 'lean-toolchain'), 1024)).toString('utf8').trim().replace(/^leanprover\/lean4:/, '');
  return { root, name: path.basename(root), files: spec.files, toolchain };
}
