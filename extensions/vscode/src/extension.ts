import * as vscode from 'vscode';
import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import { randomUUID } from 'node:crypto';
import { execFile, ChildProcess } from 'node:child_process';
import { promisify } from 'node:util';
import { buildInvocation, controllerEnv, endpoint, keyId, RunSettings } from './invocation';
import { launchController, stopController } from './controller';
import { CandidateReceipt, candidateReceipt, checkCandidateReceipt, reviewDocumentName, sourceHash } from './candidate';
import { containedFile, inside, readArtifact, sourceTarget } from './paths';
import { exists, leanFiles, projectSpec, ProjectSpec, snapshotProject } from './project';
import { Data, groupTurns, reasoningText, streamPreview, TRACE_LIMITS, TraceReader } from './trace';
import { workflows, Workflow, isWorkflow } from './workflows';
import { publicReview, ReviewSession, reviewDiff, reviewStatus, unchangedSinceReview } from './review';
import { leanLemmaRanges } from './leanLenses';
import { dockerAvailable, dockerExecutable, prepareDockerRuntime, useDocker, verifyDockerRuntime, ensureDockerRunStopped, containerName } from './docker';
import { projectRuntime, checkProjectPackages } from './runtime';
import { HistoryRun, HistoryFilter, defaultHistoryFilter, historyPage, runTitle, recoverRuns, writeRunMetadata, checkRunDeletion, deleteRunFiles, deletedRunIds, rememberRunDeletion, validHistoryRun } from './runHistory';
import { lakeProjectRoot, workspaceProject, WorkspaceProject } from './workspaceProjects';
import { collectNotes, NotesPlan, notesPrompt, writeNotesInput } from './notes';
import { compatibleProject, installProfile, RuntimeLock, setupPlatform } from './setup';

interface Run extends HistoryRun {
  id: string; directory: string; root?: string; files: string[]; workflow: string; model?: string;
  prompt?: string; parentRun?: string; accepted?: Record<string, string>; dismissed?: boolean; newFiles?: string[]; noteSources?: { name: string; hash: string; output: string }[];
  started: number; status: string; exitCode?: number | null; traceFile?: string; controllerPid?: number; receipts?: Record<string, CandidateReceipt>;
}
const runCommand = promisify(execFile);
type Scope = 'file' | 'selection' | 'files' | 'project';
interface TaskInput { workflow: Workflow; prompt: string; continueFrom?: string; notes?: NotesPlan }
class Eureka implements vscode.Disposable, vscode.WebviewViewProvider {
  private panel?: vscode.WebviewPanel;
  private sidebar?: vscode.WebviewView;
  private panelTab = 'trace';
  private reviewSession?: ReviewSession;
  private lastLeanEditor?: vscode.TextEditor;
  private keyStatus?: { endpoint: string; configured: boolean; noBearerAuth: boolean };
  private status = vscode.window.createStatusBarItem('eureka.status', vscode.StatusBarAlignment.Left, 20);
  private diagnostics = vscode.languages.createDiagnosticCollection('Eureka candidate');
  private runs: Run[];
  private readers = new Map<string, TraceReader>();
  private processes = new Map<string, ChildProcess>();
  private ownedRuns = new Set<string>();
  private selected?: string;
  private timer: NodeJS.Timeout;
  private refreshing = false;
  private output = vscode.window.createOutputChannel('Eureka');
  private virtual = new Map<string, string>();
  private subscriptions: vscode.Disposable[] = [];
  private disposed = false;
  private launching = false;
  private pageSize = 100;
  private agentFilter = 'all';
  private settingUp = false;
  private historyFilters = new WeakMap<vscode.Webview, HistoryFilter>();
  private historyReady: Promise<void>;
  private saveQueue: Promise<void> = Promise.resolve();
  private metadataSnapshots = new Map<string, string>();
  private deletingRuns = false;
  private projectCatalog?: { expires: number; projects: WorkspaceProject[] };
  constructor(private context: vscode.ExtensionContext) {
    this.runs = context.globalState.get<Run[]>('runs', []).filter(validHistoryRun).map(r => ({ ...r, status: ['running', 'starting', 'stopping'].includes(r.status) ? 'controller unavailable' : r.status }));
    this.selected = this.runs[0]?.id;
    for (const run of this.runs) this.metadataSnapshots.set(run.id, JSON.stringify(run));
    this.historyReady = this.restoreHistory();
    this.lastLeanEditor = this.leanEditor();
    this.status.command = 'eureka.openAssistant'; this.status.text = '$(sparkle) Eureka'; this.status.tooltip = 'Open Eureka'; this.status.show();
    this.subscriptions.push(this.status, this.diagnostics,
      vscode.window.registerWebviewViewProvider('eureka.assistant', this, { webviewOptions: { retainContextWhenHidden: true } }),
      vscode.window.onDidChangeActiveTextEditor(editor => { if (editor?.document.uri.scheme === 'file' && editor.document.fileName.endsWith('.lean')) this.lastLeanEditor = editor; void this.refresh(); }),
      vscode.window.onDidChangeTextEditorSelection(() => { void this.refresh(); }),
      context.secrets.onDidChange(() => { this.keyStatus = undefined; void this.refresh(); }));
    this.subscriptions.push(vscode.workspace.onDidCloseTextDocument(doc => { if (doc.uri.scheme === 'eureka-record') this.virtual.delete(doc.uri.toString()); }));
    this.subscriptions.push(vscode.workspace.registerTextDocumentContentProvider('eureka-record', { provideTextDocumentContent: uri => this.virtual.get(uri.toString()) ?? '' }));
    const register = (name: string, fn: (...args: any[]) => unknown) => this.subscriptions.push(vscode.commands.registerCommand(`eureka.${name}`, (...args: any[]) => this.guard(() => fn(...args))));
    register('autoformalizeNotes', (uri?: vscode.Uri, uris?: vscode.Uri[]) => this.formalizeNotes(uris?.length ? uris : uri ? [uri] : undefined));
    register('runFile', () => this.run('file'));
    register('runSelection', () => this.run('selection'));
    register('runFiles', (uri?: vscode.Uri, uris?: vscode.Uri[]) => this.run('files', uris?.length ? uris : uri ? [uri] : undefined));
    register('runProject', () => this.run('project'));
    register('prepareProject', () => this.prepare());
    register('configureModel', () => this.configureModel());
    register('clearKey', async () => { await context.secrets.delete(keyId(this.settings().baseUrl)); void vscode.window.showInformationMessage('Removed the saved API key for this endpoint.'); });
    register('openDashboard', () => this.dashboard('trace'));
    register('openAssistant', () => vscode.commands.executeCommand('eureka.assistant.focus'));
    register('openHome', async () => { await vscode.commands.executeCommand('eureka.assistant.focus'); this.navigate('home'); await this.refresh(); });
    register('openProofFile', (root?: string, file?: string) => this.openProofFile(root, file));
    register('newTask', async () => { this.selected = undefined; this.reviewSession = undefined; await vscode.commands.executeCommand('eureka.assistant.focus'); this.navigate('task'); await this.refresh(); });
    register('browseRuns', async () => { await vscode.commands.executeCommand('eureka.assistant.focus'); this.navigate('runs'); await this.refresh(); });
    register('switchRun', () => this.switchRun());
    register('deleteRuns', () => this.deleteRuns());
    register('reviewChanges', () => this.openReview());
    register('openFullComparison', () => this.openComparison(this.reviewSession?.id));
    register('showFindings', () => this.showProblems());
    register('applyReviewedChanges', () => this.acceptReview(this.reviewSession?.id, undefined, true));
    register('undoReviewedChanges', () => this.undoReview(this.reviewSession?.id));
    register('discardReviewedChanges', () => this.discardReview(this.reviewSession?.id));
    register('runAtSelection', async (uri: vscode.Uri, range: vscode.Range, workflow: Workflow) => {
      this.trusted(); if (!uri || !range || !isWorkflow(workflow) || uri.scheme !== 'file' || !vscode.workspace.getWorkspaceFolder(uri)) throw new Error('Choose a Lean declaration inside your workspace.');
      const editor = await vscode.window.showTextDocument(uri); editor.selection = new vscode.Selection(range.start, range.end); this.lastLeanEditor = editor;
      await this.run('selection', [uri], { workflow, prompt: `Run ${workflow} on the selected Lean declaration. Preserve the surrounding project and check the result with Lean.` });
    });
    register('runFolder', async (uri?: vscode.Uri) => {
      const root = await this.root(uri ? [uri] : undefined); if (!root) return;
      const spec = await projectSpec(root) ?? await this.prepare(root); if (!spec) return;
      const selected = uri ? spec.files.filter(f => inside(uri.fsPath, path.join(root, f))) : spec.files;
      if (!selected.length) throw new Error('No configured proof files are inside this folder.');
      return this.run('files', selected.map(f => vscode.Uri.file(path.join(root, f))));
    });
    this.registerLanguageActions();
    register('openTrace', () => this.openTrace());
    register('stop', () => this.stop());
    register('checkSetup', () => this.checkSetup());
    register('setup', () => this.setup());
    this.timer = setInterval(() => { void this.guard(() => this.refresh()); }, 1500);
  }
  private async guard(fn: () => unknown) {
    try { await this.historyReady; await fn(); } catch (e) {
      const error = e instanceof Error ? e.message : String(e);
      for (const view of this.webviews()) void view.postMessage({ type: 'error', message: error });
      if (!this.sidebar?.visible && !this.panel?.visible) void vscode.window.showErrorMessage(`Eureka: ${error}`);
    }
  }
  private trusted() { if (!vscode.workspace.isTrusted) throw new Error('Trust the workspace before running the harness or applying a candidate.'); }
  private dockerMode() { return useDocker(vscode.workspace.getConfiguration('eureka').get('executionBackend', 'auto')); }
  private settings(root?: string): RunSettings {
    const c = vscode.workspace.getConfiguration('eureka', root ? vscode.Uri.file(root) : undefined);
    const settings = Object.fromEntries(['harnessPath', 'packagesPath', 'image', 'baseUrl', 'model', 'noBearerAuth', 'logprobs', 'maxTurns', 'maxOutputTokens', 'agents', 'memoryMiB', 'cpus', 'effort'].map(k => [k, c.get(k)])) as unknown as RunSettings;
    // Host-owned profiles let projects retain different compiler/dependency pins.
    const selected = projectRuntime(settings, root, vscode.workspace.getConfiguration('eureka').get('projectRuntimes', {}));
    return this.dockerMode() ? { ...selected, harnessPath: '/opt/eureka', packagesPath: '/opt/eureka/packages' } : selected;
  }
  private saveRuns(): Promise<void> {
    this.saveQueue = this.saveQueue.catch(() => {}).then(async () => {
      await this.pruneDeletedRuns();
      await this.context.globalState.update('runs', this.runs.map(r => ({ ...r })));
      for (const run of this.runs) {
        const json = JSON.stringify(run);
        if (this.metadataSnapshots.get(run.id) === json) continue;
        await writeRunMetadata(this.context.globalStorageUri.fsPath, run, json);
        this.metadataSnapshots.set(run.id, json);
      }
    });
    return this.saveQueue;
  }
  private async pruneDeletedRuns() {
    const deleted = await deletedRunIds(this.context.globalStorageUri.fsPath);
    const removed = this.runs.filter(r => deleted.has(r.id) && !this.processes.has(r.id)).map(r => r.id);
    this.runs = this.runs.filter(r => !deleted.has(r.id) || this.processes.has(r.id));
    if (removed.length) for (const view of this.webviews()) void view.postMessage({ type: 'historyDeleted', ids: removed });
    for (const id of deleted) { this.readers.delete(id); this.metadataSnapshots.delete(id); }
    if (this.selected && deleted.has(this.selected)) { this.selected = undefined; this.reviewSession = undefined; }
  }
  private async restoreHistory() {
    try {
      await this.pruneDeletedRuns();
      const recovered = await recoverRuns<Run>(this.context.globalStorageUri.fsPath, this.runs);
      for (const run of recovered) this.metadataSnapshots.set(run.id, JSON.stringify(run));
      this.runs.push(...recovered); this.runs.sort((a, b) => b.started - a.started);
      if (recovered.length) await this.saveRuns();
    } catch (e) { this.output.appendLine(`Could not recover older runs: ${String(e)}`); }
  }
  private async selectRun(id: string) {
    if (!this.runs.some(r => r.id === id)) throw new Error('This run is no longer in history.');
    this.selected = id; this.reviewSession = undefined; this.pageSize = 100; this.agentFilter = 'all';
    this.navigate('task'); await this.refresh();
  }
  private async switchRun() {
    const picked = await vscode.window.showQuickPick(this.runs.map(run => ({ label: runTitle(run), description: `${run.status} · ${run.root ? path.basename(run.root) : 'Imported trace'}`, detail: `${new Date(run.started).toLocaleString()} · ${run.files.join(', ')}`, id: run.id })), { title: 'Eureka: Switch Run', placeHolder: 'Search tasks, projects or files', matchOnDescription: true, matchOnDetail: true });
    if (picked) { await vscode.commands.executeCommand('eureka.assistant.focus'); await this.selectRun(picked.id); }
  }
  private async renameRun(id: string) {
    const run = this.runs.find(r => r.id === id); if (!run) return;
    const title = await vscode.window.showInputBox({ title: 'Rename Eureka run', value: runTitle(run), validateInput: s => !s.trim() || s.trim().length > 120 ? 'Enter a name of 1–120 characters.' : undefined });
    if (title === undefined || !this.runs.includes(run)) return;
    run.title = title.trim(); await this.saveRuns(); await this.refresh();
  }
  private async deleteRuns(ids?: string[]) {
    this.trusted();
    if (this.deletingRuns) return;
    if (!ids) {
      const picked = await vscode.window.showQuickPick(this.runs.filter(r => !this.processes.has(r.id)).map(r => ({ label: runTitle(r), description: `${r.status} · ${r.root ? path.basename(r.root) : 'Imported trace'}`, id: r.id })), { title: 'Eureka: Delete Saved Runs', canPickMany: true, matchOnDescription: true });
      ids = picked?.map(r => r.id);
    }
    if (!ids?.length) return;
    const targets = [...new Set(ids)].map(id => this.runs.find(r => r.id === id));
    if (targets.some(r => !r)) throw new Error('A selected run is no longer in history. Refresh the Runs view.');
    const runs = targets as Run[];
    if (this.reviewSession?.busy && runs.some(r => r.id === this.reviewSession?.runId)) throw new Error('Wait for the current review operation before deleting this run.');
    this.deletingRuns = true;
    try {
      await this.refresh();
      for (const run of runs) if (run.dockerContainer) await ensureDockerRunStopped(run.directory);
      const directories = await Promise.all(runs.map(r => checkRunDeletion(this.context.globalStorageUri.fsPath, r, this.processes.has(r.id))));
      const saved = directories.filter(Boolean).length;
      const detail = runs.slice(0, 8).map(runTitle).join('\n') + (runs.length > 8 ? `\n…and ${runs.length - 8} more` : '') + `\n\n${saved ? 'Saved traces, snapshots and candidates will be permanently deleted. ' : ''}Workspace files are kept. Imported trace files are kept; only their history entries are removed.`;
      const confirmed = await vscode.window.showWarningMessage(`Delete ${runs.length} ${runs.length === 1 ? 'run' : 'runs'} from Eureka?`, { modal: true, detail }, 'Delete');
      if (confirmed !== 'Delete') return;
      const removed: string[] = [];
      try {
        for (const run of runs) {
          if (this.reviewSession?.busy && run.id === this.reviewSession.runId) throw new Error('A review operation started. Wait before deleting the remaining runs.');
          if (run.dockerContainer) await ensureDockerRunStopped(run.directory);
          await deleteRunFiles(this.context.globalStorageUri.fsPath, run, this.processes.has(run.id));
          await rememberRunDeletion(this.context.globalStorageUri.fsPath, run.id);
          this.runs = this.runs.filter(r => r.id !== run.id); this.readers.delete(run.id); this.metadataSnapshots.delete(run.id); this.ownedRuns.delete(run.id);
          if (this.selected === run.id) { this.selected = undefined; this.reviewSession = undefined; }
          removed.push(run.id);
        }
      } finally {
        for (const view of this.webviews()) void view.postMessage({ type: 'historyDeleted', ids: removed });
        await this.saveRuns(); await this.refresh();
      }
      void vscode.window.showInformationMessage(`Deleted ${removed.length} ${removed.length === 1 ? 'run' : 'runs'} from Eureka.`);
    } finally { this.deletingRuns = false; await this.refresh(); }
  }
  private getRun() { return this.runs.find(r => r.id === this.selected); }
  private reader(run: Run) {
    let reader = this.readers.get(run.id);
    if (!reader) { if (this.readers.size >= 2) { const old = [...this.readers.keys()].find(id => id !== this.selected); if (old) this.readers.delete(old); } reader = new TraceReader(run.traceFile ?? path.join(run.directory, 'trace.jsonl')); this.readers.set(run.id, reader); }
    return reader;
  }
  private async root(uris?: vscode.Uri[]): Promise<string | undefined> {
    const editorUri = this.leanEditor()?.document.uri;
    let uri = uris?.[0] ?? (editorUri?.scheme === 'file' && editorUri.fsPath.endsWith('.lean') ? editorUri : undefined);
    if (!uri) {
      const folder = vscode.workspace.workspaceFolders?.length === 1 ? vscode.workspace.workspaceFolders[0] : await vscode.window.showWorkspaceFolderPick();
      uri = folder?.uri;
    }
    if (!uri || uri.scheme !== 'file') throw new Error('Open a local Lake project first.');
    const folder = vscode.workspace.getWorkspaceFolder(uri);
    if (!folder) throw new Error('Choose files inside an open workspace folder.');
    const root = await lakeProjectRoot(uri.fsPath, folder.uri.fsPath);
    if (root) return root;
    throw new Error('No lean-toolchain found above the selected file inside this workspace.');
  }
  private async projects(): Promise<WorkspaceProject[]> {
    if (this.projectCatalog && this.projectCatalog.expires > Date.now()) return this.projectCatalog.projects;
    const configs = await vscode.workspace.findFiles('**/{.eureka/project.json,config.json}', '**/{.git,.lake,.beam,node_modules,target,runs,store,lean-packages,lean-packages-dev}/**', 200);
    const roots = [...new Set(configs.map(uri => uri.fsPath.endsWith(path.join('.eureka', 'project.json')) ? path.dirname(path.dirname(uri.fsPath)) : path.dirname(uri.fsPath)))];
    const projects: WorkspaceProject[] = []; let targets = 0;
    for (const root of roots) {
      try {
        const folder = vscode.workspace.getWorkspaceFolder(vscode.Uri.file(root)); if (!folder) continue;
        const project = await workspaceProject(root, folder.uri.fsPath);
        if (project) { if (targets + project.files.length > 2000) break; targets += project.files.length; projects.push(project); }
      } catch { /* One malformed project must not hide other usable projects. */ }
    }
    projects.sort((a, b) => a.root.localeCompare(b.root));
    this.projectCatalog = { expires: Date.now() + 5000, projects }; return projects;
  }
  private async openProofFile(root?: string, file?: string): Promise<boolean> {
    this.trusted();
    if (root === undefined || file === undefined) {
      this.projectCatalog = undefined;
      const projects = await this.projects();
      const selected = await vscode.window.showQuickPick(projects.flatMap(p => p.files.map(file => ({ label: `${p.name} · ${file}`, description: p.toolchain, detail: p.root, root: p.root, file }))), { title: 'Eureka: Open a Configured Proof File', placeHolder: 'Search projects or proof files', matchOnDescription: true, matchOnDetail: true });
      if (!selected) return false; root = selected.root; file = selected.file;
    }
    const folder = vscode.workspace.getWorkspaceFolder(vscode.Uri.file(root));
    if (!folder || !path.isAbsolute(root) || await lakeProjectRoot(root, folder.uri.fsPath) !== root) throw new Error('Choose a Lake project inside the open workspace.');
    const spec = await projectSpec(root, folder.uri.fsPath);
    if (!spec?.files.includes(file)) throw new Error('This file is no longer a configured proof target. Refresh the project picker.');
    const uri = vscode.Uri.file(await sourceTarget(root, file, false));
    this.lastLeanEditor = await vscode.window.showTextDocument(uri, { preview: false });
    await this.refresh(); return true;
  }
  private async homeContext() {
    const projects = await this.projects(), editor = this.leanEditor();
    let root: string | undefined, error: string | undefined;
    if (editor) {
      const folder = vscode.workspace.getWorkspaceFolder(editor.document.uri);
      try { if (folder) root = await lakeProjectRoot(editor.document.uri.fsPath, folder.uri.fsPath); } catch (e) { error = String(e); }
    }
    const project = projects.find(p => p.root === root);
    const file = root && editor ? path.relative(root, editor.document.uri.fsPath).split(path.sep).join('/') : undefined;
    return { projects: projects.map(({ root, name, toolchain, files }) => ({ root, name, toolchain, fileCount: files.length })), project: root ? { root, name: path.basename(root), toolchain: project?.toolchain, files: project?.files ?? [], file, configured: !!file && !!project?.files.includes(file) } : undefined, error,
      recent: [...this.runs].sort((a, b) => Number(this.processes.has(b.id)) - Number(this.processes.has(a.id)) || b.started - a.started).slice(0, 4).map(r => ({ id: r.id, title: runTitle(r), project: r.root ? path.basename(r.root) : 'Imported trace', status: r.status, active: this.processes.has(r.id), started: r.started })),
      activeCount: this.processes.size };
  }
  private async prepare(root?: string): Promise<ProjectSpec | undefined> {
    this.trusted();
    root ??= await this.root();
    if (!root) return;
    const old = await projectSpec(root);
    if (old?.prepared) {
      await vscode.window.showTextDocument(vscode.Uri.file(path.join(root, 'config.json')));
      void vscode.window.showInformationMessage('This project already has an Eureka template. Edit config.json and proof-files.json to set its proof scope.');
      return old;
    }
    const files = await leanFiles(root);
    const selected = await vscode.window.showQuickPick(files.map(label => ({ label, picked: old?.files.includes(label) ?? false })), { canPickMany: true, title: 'Eureka: proof files the agent may edit', placeHolder: 'Dependencies remain readable; these are the editable proof targets.' });
    if (!selected?.length) return;
    const theoremNames = await vscode.window.showInputBox({ title: 'Eureka: required theorem declarations', prompt: 'Fully qualified names, separated by commas. Every proof obligation must be listed.', value: old?.verification.theorem_names.join(', ') ?? '', validateInput: s => s.split(',').some(n => !n.trim()) ? 'Enter fully qualified theorem names.' : undefined });
    if (theoremNames === undefined) return;
    const spec: ProjectSpec = { files: selected.map(s => s.label), prepared: false, verification: {
      challenge_module: 'EurekaVSCode.Challenge', solution_module: 'EurekaVSCode.Solution',
      theorem_names: theoremNames.split(',').map(n => n.trim()),
      definition_names: old?.verification.definition_names ?? [],
      permitted_axioms: old?.verification.permitted_axioms ?? ['propext', 'Quot.sound', 'Classical.choice'],
    } };
    const dir = path.join(root, '.eureka');
    await fs.mkdir(dir, { recursive: true });
    const destination = path.join(dir, 'project.json');
    // Reject symlink configuration files before writing into the workspace.
    if ((await fs.lstat(dir)).isSymbolicLink() || (await exists(destination) && (await fs.lstat(destination)).isSymbolicLink())) throw new Error('Project configuration must be a regular file inside the workspace.');
    await fs.writeFile(destination, JSON.stringify({ proof_files: spec.files, verification: spec.verification }, null, 2) + '\n');
    this.projectCatalog = undefined;
    await vscode.window.showTextDocument(vscode.Uri.file(destination));
    return spec;
  }
  private async configureModel() {
    const c = vscode.workspace.getConfiguration('eureka');
    const base = await vscode.window.showInputBox({ title: 'Eureka: model endpoint', prompt: 'Responses-compatible API base. Native Anthropic requires a gateway.', value: c.get('baseUrl'), validateInput: s => { try { endpoint(s); return undefined; } catch (e) { return (e as Error).message; } } });
    if (base === undefined) return;
    const model = await vscode.window.showInputBox({ title: 'Eureka: model identifier', value: c.get('model'), validateInput: s => !s.trim() ? 'Enter the model identifier.' : undefined });
    if (model === undefined) return;
    const auth = await vscode.window.showQuickPick(['API key stored in VS Code SecretStorage', 'No bearer authentication (local endpoint)'], { title: 'Eureka: endpoint authentication' });
    if (!auth) return;
    const noBearer = auth.startsWith('No bearer');
    let key: string | undefined;
    if (!noBearer) {
      key = await vscode.window.showInputBox({ title: 'Eureka: API key', password: true, ignoreFocusOut: true, prompt: 'Stored for this endpoint only. Never written into project settings or trace files.', validateInput: s => !s.trim() ? 'Enter an API key.' : undefined });
      if (key === undefined) return;
    }
    const logprobs = await vscode.window.showQuickPick([
      { label: 'Require output token logprobs', value: true },
      { label: 'Allow responses without logprobs', description: 'For providers that omit scores, including some DeepSeek turns', value: false },
    ], { title: 'Eureka: token score policy' });
    if (!logprobs) return;
    const url = endpoint(base);
    if (key) await this.context.secrets.store(keyId(url), key.trim());
    for (const [name, value] of Object.entries({ baseUrl: url, model: model.trim(), noBearerAuth: noBearer, logprobs: logprobs.value })) await c.update(name, value, vscode.ConfigurationTarget.Global);
    void vscode.window.showInformationMessage('Model configured. Use “Eureka: Check Runtime Setup” to check the local harness.');
  }
  private async runtime(settings: RunSettings, root?: string) {
    if (!setupPlatform(process.platform).supported) throw new Error(setupPlatform(process.platform).title);
    if (!path.isAbsolute(settings.harnessPath)) throw new Error('Set eureka.harnessPath to the absolute path of a separate built dev checkout.');
    if (this.dockerMode()) return prepareDockerRuntime(settings.image, root);
    await fs.access(path.join(settings.harnessPath, 'harness/target/debug/harness'), fs.constants.X_OK);
    await fs.access(path.join(settings.harnessPath, 'lean-beam/skills/lean-beam/SKILL.md'));
    await fs.access(settings.packagesPath || path.join(settings.harnessPath, 'lean-packages-dev'));
    if (root) await checkProjectPackages(root, settings);
    const env = controllerEnv(undefined);
    if (settings.maxTurns === 0) {
      const help = await runCommand(path.join(settings.harnessPath, 'harness/target/debug/harness'), ['--help'], { env, timeout: 15000 });
      if (!help.stdout.includes('--unlimited-turns')) throw new Error('This harness predates unlimited turns. Update it with “Eureka: Set Up Local Runtime”, or select a newer checkout before using eureka.maxTurns = 0.');
    }
    for (const [cmd, args] of [['elan', ['--version']], ['bwrap', ['--version']], ['systemd-run', ['--user', '--wait', '--pipe', '--quiet', 'true']], ['docker', ['info', '--format', '{{.ServerVersion}}']]] as [string, string[]][]) {
      try { await runCommand(cmd, args, { env, timeout: 15000 }); } catch { throw new Error(`${cmd} is unavailable or not ready on this extension host. See the runtime setup guide.`); }
    }
    try { await runCommand('docker', ['image', 'inspect', settings.image], { env, timeout: 15000 }); }
    catch { throw new Error(`Docker image ${settings.image} is missing. Build a runtime matching this project's compiler.`); }
  }
  private async checkSetup() {
    this.trusted();
    const root = await this.root();
    if ((!this.dockerMode() && !this.settings(root).harnessPath) || (this.dockerMode() && this.settings(root).image === 'eureka-lean:dev')) {
      await this.setup(); return;
    }
    await vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title: 'Checking Eureka runtime' }, () => this.runtime(this.settings(root), root));
    void vscode.window.showInformationMessage('Harness, Beam skill, packages, Docker image, elan and systemd user session are available. Each run also checks exact compiler and dependency revisions before calling the model.');
  }
  private async setup(): Promise<boolean> {
    this.trusted();
    if (this.settingUp) throw new Error('Setup is already running. Follow its terminal progress.');
    if (this.processes.size) throw new Error('Finish or stop active runs before changing the runtime installation.');
    const platform = setupPlatform(process.platform);
    if (!platform.supported) {
      await vscode.window.showInformationMessage(platform.title);
      return false;
    }
    if (this.dockerMode()) return this.setupDocker();
    const mode = await vscode.window.showQuickPick([
      { label: 'Set up a managed runtime', description: 'Install user-scoped Rust/elan, fetch the pinned harness, build Docker runtime; reuse system dependencies', mode: 'user' },
      { label: 'Set up runtime and missing system dependencies', description: 'Ubuntu 24.04. Sudo may install packages, a scoped Bubblewrap policy, and Docker-group access (host-level privilege); reconnect may be needed', mode: 'system' },
      { label: 'Use an existing Eureka dev checkout', description: 'Keep your installed tools and matching runtime', mode: 'existing' },
    ], { title: 'Eureka: runtime setup', placeHolder: 'Setup runs visibly in a terminal, downloads toolchains and builds a large image. It can be resumed.' });
    if (!mode) return false;
    if (mode.mode === 'existing') {
      const picked = await vscode.window.showOpenDialog({ canSelectFolders: true, canSelectFiles: false, canSelectMany: false, title: 'Choose the installed Eureka dev checkout' });
      if (!picked?.[0]) return false;
      await vscode.workspace.getConfiguration('eureka').update('harnessPath', picked[0].fsPath, vscode.ConfigurationTarget.Global);
      await this.checkSetup(); return true;
    }
    const lock: RuntimeLock = JSON.parse(await fs.readFile(vscode.Uri.joinPath(this.context.extensionUri, 'runtime-lock.json').fsPath, 'utf8'));
    const storage = this.context.globalStorageUri.fsPath;
    const profile = installProfile(storage, lock);
    // Reject unsupported project pins before downloading/building a stock runtime.
    if (vscode.workspace.workspaceFolders?.length) {
      const root = await this.root().catch(() => undefined);
      if (root && await exists(path.join(root, 'lake-manifest.json'))) {
        const issue = compatibleProject(lock, await fs.readFile(path.join(root, 'lean-toolchain'), 'utf8'), JSON.parse(await fs.readFile(path.join(root, 'lake-manifest.json'), 'utf8')));
        if (issue) throw new Error(issue);
      }
    }
    this.settingUp = true;
    const setupId = randomUUID();
    let completion: vscode.Disposable | undefined;
    try {
      const env = Object.fromEntries(Object.entries(controllerEnv(undefined)).filter((entry): entry is [string, string] => typeof entry[1] === 'string'));
      const task = new vscode.Task({ type: 'eureka-setup', id: setupId }, vscode.TaskScope.Global, 'Set up Eureka runtime', 'Eureka', new vscode.ProcessExecution('/bin/bash', [
        vscode.Uri.joinPath(this.context.extensionUri, 'scripts/setup-linux.sh').fsPath,
        '--root', profile.root, '--revision', lock.harnessRevision, '--rust', lock.rustToolchain,
        '--lean', lock.leanToolchain, '--image', profile.image, ...(mode.mode === 'system' ? ['--allow-system'] : []),
      ], { env }));
      task.presentationOptions = { reveal: vscode.TaskRevealKind.Always, panel: vscode.TaskPanelKind.Dedicated, focus: true, clear: false };
      const ended = new Promise<number | undefined>(resolve => { completion = vscode.tasks.onDidEndTaskProcess(e => { if (e.execution.task.definition.id === setupId) resolve(e.exitCode); }); });
      await vscode.tasks.executeTask(task);
      const code = await ended;
      if (code !== 0) {
        void vscode.window.showWarningMessage(`Eureka setup ${code === 23 ? 'needs Docker access or a Linux sign-out/reconnect' : code === 21 ? 'needs a working systemd user session' : code === 22 ? 'needs Bubblewrap user-namespace permission' : 'did not finish'}. The terminal explains the next step. Run setup again to resume.`);
        return false;
      }
      const receipt = path.join(profile.root, 'ready.json');
      const ready = JSON.parse(await fs.readFile(receipt, 'utf8'));
      if (ready.revision !== lock.harnessRevision || ready.source !== profile.source || ready.packages !== profile.packages || ready.image !== profile.image) throw new Error('Setup completion record does not match the selected runtime.');
      const config = vscode.workspace.getConfiguration('eureka');
      for (const [key, value] of Object.entries({ harnessPath: profile.source, packagesPath: profile.packages, image: profile.image })) await config.update(key, value, vscode.ConfigurationTarget.Global);
      await this.runtime(this.settings());
      void vscode.window.showInformationMessage('Eureka runtime is ready. The installer checked Docker bind mounts and the independent verifier without a model call. Configure your model and choose a Lean workflow.');
      return true;
    } finally { completion?.dispose(); this.settingUp = false; }
  }
  private async setupDocker() {
    await dockerAvailable();
    const selected = await vscode.window.showQuickPick([
      { label: 'Lean core', description: 'Download the prebuilt runtime for projects without external packages.', image: 'ghcr.io/by-eureka/eureka-runtime:0.1.0-core' },
      { label: 'Mathlib', description: 'Download the pinned Lean/Mathlib runtime. Larger download.', image: 'ghcr.io/by-eureka/eureka-runtime:0.1.0-mathlib' },
      { label: 'Use an existing runtime image', description: 'A locally built or already downloaded Eureka runtime.', image: '' },
    ], { title: 'Eureka: Choose a Docker Runtime', placeHolder: 'Docker manages the runtime. No Rust or Linux VM setup is needed.' });
    if (!selected) return false;
    const image = selected.image || await vscode.window.showInputBox({ title: 'Eureka runtime image', value: this.settings().image, prompt: 'A trusted Eureka runtime image name or immutable digest.' });
    if (!image?.trim()) return false;
    this.settingUp = true;
    let completion: vscode.Disposable | undefined;
    try {
      if (selected.image) {
        const id = randomUUID();
        const task = new vscode.Task({ type: 'eureka-setup', id }, vscode.TaskScope.Global, 'Download Eureka runtime', 'Eureka', new vscode.ProcessExecution(dockerExecutable(), ['pull', image]));
        task.presentationOptions = { reveal: vscode.TaskRevealKind.Always, panel: vscode.TaskPanelKind.Dedicated, focus: false };
        const ended = new Promise<number | undefined>(resolve => { completion = vscode.tasks.onDidEndTaskProcess(e => { if (e.execution.task.definition.id === id) resolve(e.exitCode); }); });
        await vscode.tasks.executeTask(task);
        if (await ended !== 0) throw new Error('Runtime download did not finish. Retry setup to resume the download.');
      }
      const root = await this.root().catch(() => undefined);
      const runtime = await vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title: 'Checking runtime and independently verifying a sample proof' }, async () => {
        const runtime = await prepareDockerRuntime(image, root);
        await verifyDockerRuntime(runtime, this.context.globalStorageUri.fsPath);
        return runtime;
      });
      await vscode.workspace.getConfiguration('eureka').update('image', runtime.image, vscode.ConfigurationTarget.Global);
      void vscode.window.showInformationMessage('Eureka is ready. Docker and independent Lean verification passed. Configure your model and start a workflow.');
      return true;
    } finally { completion?.dispose(); this.settingUp = false; }
  }
  private async formalizeNotes(uris?: vscode.Uri[]) {
    this.trusted();
    const root = await this.root(); if (!root) return;
    if (!uris?.length) {
      const kind = await vscode.window.showQuickPick(['Select note files', 'Select a notes folder'], { title: 'Autoformalize notes into Lean' }); if (!kind) return;
      uris = await vscode.window.showOpenDialog({ canSelectMany: kind === 'Select note files', canSelectFiles: kind === 'Select note files', canSelectFolders: kind !== 'Select note files', openLabel: 'Use these notes', filters: kind === 'Select note files' ? { Notes: ['md', 'markdown', 'txt', 'tex'] } : undefined });
    }
    if (!uris?.length) return;
    const lake = await fs.readFile(path.join(root, await exists(path.join(root, 'lakefile.toml')) ? 'lakefile.toml' : 'lakefile.lean'), 'utf8');
    const libraries = [...lake.matchAll(/\[\[lean_lib\]\]\s*name\s*=\s*"([A-Za-z][A-Za-z0-9_]*)"|\blean_lib\s+[«"]?([A-Za-z][A-Za-z0-9_]*)/g)].map(m => m[1] || m[2]).filter(n => n !== 'EurekaVSCode');
    if (!libraries.length) throw new Error('Add a named Lean library to this project’s lakefile before generating note modules.');
    const folder = await vscode.window.showInputBox({ title: 'Where should the Lean modules go?', value: `${libraries[0]}/FormalizedNotes`, prompt: 'One new module per note file. Files are created only when you accept the result.', validateInput: value => libraries.includes(value.split('/')[0]) ? undefined : 'Choose a folder under a declared Lean library: ' + libraries.join(', ') });
    if (!folder) return;
    const instructions = await vscode.window.showInputBox({ title: 'Formalization instructions', prompt: 'Conventions, priorities, intended imports, or sections to focus on. Leave empty to process every note.' }); if (instructions === undefined) return;
    const plan = await collectNotes(uris.map(u => { if (u.scheme !== 'file') throw new Error('Choose files on this extension host.'); return u.fsPath; }), folder, instructions);
    for (const source of plan.sources) if (await exists(await sourceTarget(root, source.output, true))) throw new Error(`${source.output} already exists. Choose a new output folder to preserve existing work.`);
    const start = await vscode.window.showQuickPick([{ label: 'Start autoformalization', description: `${plan.sources.length} notes → ${plan.sources.length} Lean modules in ${folder}`, detail: `${(plan.sources.reduce((n, f) => n + Buffer.byteLength(f.text), 0) / 1024).toFixed(0)} KiB of UTF-8 text; uses your configured model and run limits. Review all translations before accepting.` }], { title: 'Notes to Lean', ignoreFocusOut: true });
    if (start) await this.run('project', [vscode.Uri.file(root)], { workflow: 'autoformalize', prompt: notesPrompt(plan), notes: plan });
  }
  private async run(scope: Scope, uris?: vscode.Uri[], input?: TaskInput) {
    this.trusted();
    if (this.launching) throw new Error('Another run is being configured. Finish or dismiss its prompts first.');
    this.launching = true;
    try {
      const editor = this.leanEditor();
      const parent = input?.continueFrom ? this.runs.find(r => r.id === input.continueFrom) : undefined;
      if (parent?.noteSources) throw new Error('Accept the proposed modules, then configure their proof targets before starting a proof follow-up.');
      const root = await this.root(parent?.root ? [vscode.Uri.file(parent.root)] : uris); if (!root) return;
      if (((!this.dockerMode() && !this.settings(root).harnessPath) || (this.dockerMode() && this.settings(root).image === 'eureka-lean:dev')) && !(await this.setup())) return;
      const settings = this.settings(root);
      const workflow = input ? { label: input.workflow } : await vscode.window.showQuickPick(workflows.map(([label, description]) => ({ label, description })), { title: 'Eureka: choose a workflow' });
      if (!workflow) return;
      const notes = input?.notes;
      let spec: ProjectSpec | undefined = notes ? { files: notes.sources.map(s => s.output), prepared: false, verification: { challenge_module: 'EurekaVSCode.Challenge', solution_module: 'EurekaVSCode.Solution', theorem_names: ['EurekaVSCode.notesAnchor'], permitted_axioms: ['propext', 'Quot.sound', 'Classical.choice'] } } : await projectSpec(root);
      if (!spec) spec = await this.prepare(root);
      if (!spec) return;
      let files: string[];
      if (parent) files = parent.files;
      else if (scope === 'project') files = spec.files;
      else if (scope === 'files') {
        if (uris?.length) files = uris.map(u => path.relative(root, u.fsPath).split(path.sep).join('/'));
        else {
          const chosen = await vscode.window.showQuickPick(spec.files, { title: 'Eureka: select proof files', canPickMany: true });
          if (!chosen?.length) return; files = chosen;
        }
      } else {
        if (!editor || editor.document.uri.scheme !== 'file' || !editor.document.fileName.endsWith('.lean')) throw new Error('Open a configured Lean proof file first.');
        files = [path.relative(root, editor.document.fileName).split(path.sep).join('/')];
      }
      if (files.some(f => !spec.files.includes(f))) {
        const outside = files.filter(f => !spec!.files.includes(f));
        const message = `${outside.join(', ')} is outside the proof scope of ${path.basename(root)}. Configured proof files: ${spec.files.join(', ')}. Open the exercise's own project file, or configure this project's proof targets.`;
        for (const view of this.webviews()) void view.postMessage({ type: 'scopeMismatch', message });
        if (this.sidebar?.visible || this.panel?.visible) return;
        const action = await vscode.window.showWarningMessage(message, 'Choose proof file', 'Configure proof targets');
        if (action === 'Choose proof file') await this.openProofFile();
        if (action === 'Configure proof targets') await this.prepare(root);
        return;
      }
      const dockerRuntime = await vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title: 'Checking Eureka runtime' }, () => this.runtime(settings, root));
      let refute: string | undefined;
      if (workflow.label === 'disprove') {
        refute = await vscode.window.showQuickPick(spec.verification.theorem_names, { title: 'Eureka: theorem to refute' });
        if (!refute) return;
      }
      const prompt = input ? input.prompt : await vscode.window.showInputBox({ title: `Eureka: ${workflow.label}`, prompt: `Instructions for ${files.join(', ')}. Results are saved for review.`, placeHolder: 'Describe the mathematical task or leave empty for the workflow default.' });
      if (prompt === undefined) return;
      let task = prompt || `Run the ${workflow.label} workflow on ${files.join(', ')}. Read the files and check your work with Lean.`;
      if (scope === 'selection') {
        if (!editor || editor.selection.isEmpty) throw new Error('Select the passage to work on first.');
        task += `\n\nFocus on this passage in ${files[0]} (lines ${editor.selection.start.line + 1}–${editor.selection.end.line + 1}). The editable scope is the whole file; review the resulting diff.\n\n${editor.document.getText(editor.selection)}`;
      }
      const key = settings.noBearerAuth ? undefined : await this.context.secrets.get(keyId(settings.baseUrl));
      if (!settings.noBearerAuth && !key) throw new Error('Use “Eureka: Configure Model and API Key” to save an API key for this endpoint.');
      const dirty = vscode.workspace.textDocuments.some(d => d.isDirty && (inside(root, d.uri.fsPath) || d.uri.fsPath === root));
      if (dirty) throw new Error('Save modified project documents before starting so the run uses the source shown in your editor.');
      const id = randomUUID(), directory = path.join(this.context.globalStorageUri.fsPath, 'runs', id);
      await fs.mkdir(path.join(directory, 'store'), { recursive: true, mode: 0o700 });
      try { await snapshotProject(root, path.join(directory, 'template'), spec, files, notes ? Object.fromEntries(notes.sources.map(s => [s.output, '-- Translation proposal from ' + s.input + '\n'])) : {}); if (notes) await writeNotesInput(path.join(directory, 'template'), notes); }
      catch (e) { await fs.rm(directory, { recursive: true, force: true }); throw e; }
      const invocation = buildInvocation(settings, directory, workflow.label, task, refute);
      if (parent) {
        if (parent.root !== root || this.processes.has(parent.id) || files.length !== parent.files.length || files.some(f => !parent.files.includes(f))) throw new Error('A follow-up must use the same project and proof files as its completed task.');
        const agent = await this.bestCandidate(parent);
        if (agent?.candidate) {
          const captured = await Promise.all(files.map(async file => ({ file, text: await readArtifact(parent.directory, files.length > 1 ? path.join(agent.candidate!, file) : agent.candidate!, 4 * 1024 * 1024) })));
          checkCandidateReceipt(parent.receipts?.[agent.id], captured);
          invocation.args.push('--seed', agent.candidate);
        }
      }
      const run: Run = { id, directory, root, files, newFiles: notes?.sources.map(s => s.output), noteSources: notes?.sources.map(({ name, hash, output }) => ({ name, hash, output })), prompt: notes ? (notes.instructions || `Formalize ${notes.sources.length} notes into ${notes.folder}`) : task, parentRun: parent?.id, workflow: workflow.label, model: settings.model, started: Date.now(), status: 'starting' };
      if (dockerRuntime) run.dockerContainer = containerName(directory);
      await fs.writeFile(path.join(directory, 'run.json'), JSON.stringify(run, null, 2), { mode: 0o600 });
      const child = launchController(invocation, directory, key, dockerRuntime ? { storage: this.context.globalStorageUri.fsPath, runtime: dockerRuntime } : undefined);
      this.runs.unshift(run); this.selected = id; this.reviewSession = undefined; this.pageSize = 100; this.agentFilter = 'all';
      this.processes.set(id, child); this.ownedRuns.add(id);
      child.once('spawn', () => {
        run.status = 'running'; run.controllerPid = child.pid;
        if (child.pid) void fs.writeFile(path.join(directory, 'pid'), String(child.pid) + '\n', { mode: 0o600 }).catch(e => this.output.appendLine(`Could not save controller PID: ${String(e)}`));
        void this.saveRuns(); void this.refresh();
      });
      child.once('error', e => { run.status = 'failed'; this.output.appendLine(`Could not start run ${id}: ${e.message}`); });
      child.once('close', code => {
        this.processes.delete(id); run.exitCode = code;
        run.status = run.status === 'stopping' ? 'stopped' : code === 0 ? 'completed' : code === 2 ? 'unfinished' : 'failed';
        void this.captureCompletedRun(run).catch(e => this.output.appendLine(`Could not capture run integrity receipts: ${String(e)}`));
        if (!this.disposed && !this.sidebar?.visible && !this.panel?.visible) void vscode.window.showInformationMessage(`Eureka: ${run.status}`, 'Review changes').then(action => { if (action) { this.selected = run.id; void this.guard(() => this.openReview()); } });
      });
      await this.saveRuns();
      if (input || this.sidebar?.visible) { await vscode.commands.executeCommand('eureka.assistant.focus'); this.navigate('task'); }
      else this.dashboard('task');
      void vscode.window.withProgress({ location: vscode.ProgressLocation.Window, title: `Eureka: ${workflow.label}`, cancellable: true }, async (_progress, token) => {
        const cancellation = token.onCancellationRequested(() => { void this.guard(() => this.stop(run.id)); });
        try { if (this.processes.has(run.id)) await new Promise<void>(resolve => child.once('close', () => resolve())); }
        finally { cancellation.dispose(); }
      });
      await this.refresh();
    } finally { this.launching = false; }
  }
  private async stop(id?: string) {
    this.trusted();
    if (!id) {
      const active = this.runs.filter(r => this.processes.has(r.id));
      const chosen = active.length === 1 ? active[0] : await vscode.window.showQuickPick(active.map(r => ({ label: `${r.workflow} · ${new Date(r.started).toLocaleTimeString()}`, run: r })), { title: 'Eureka: stop run' }).then(p => p?.run);
      id = chosen?.id;
    }
    if (!id) return;
    const child = this.processes.get(id), run = this.runs.find(r => r.id === id);
    if (!child || !run) throw new Error('This extension session does not own that controller. Stop it from its original host session.');
    run.status = 'stopping'; stopController(child); await this.saveRuns(); await this.refresh();
  }
  private leanEditor(): vscode.TextEditor | undefined {
    const active = vscode.window.activeTextEditor;
    if (active?.document.uri.scheme === 'file' && active.document.fileName.endsWith('.lean')) return active;
    return this.lastLeanEditor && !this.lastLeanEditor.document.isClosed ? this.lastLeanEditor : undefined;
  }
  private webviews(): vscode.Webview[] { return [this.panel?.webview, this.sidebar?.webview].filter((v): v is vscode.Webview => !!v); }
  private navigate(tab: string) { this.panelTab = tab; for (const view of this.webviews()) void view.postMessage({ type: 'navigate', tab }); }
  resolveWebviewView(view: vscode.WebviewView) {
    this.sidebar = view;
    view.webview.options = { enableScripts: true, localResourceRoots: [vscode.Uri.joinPath(this.context.extensionUri, 'media')] };
    view.webview.onDidReceiveMessage(message => { void this.guard(() => this.message(message, view.webview)); }, undefined, this.subscriptions);
    view.webview.html = this.webviewHtml(view.webview, 'sidebar');
    view.onDidDispose(() => { this.sidebar = undefined; });
    view.onDidChangeVisibility(() => { if (view.visible) void this.refresh(); });
  }
  private webviewHtml(webview: vscode.Webview, layout: string) {
    const nonce = randomUUID().replaceAll('-', '');
    const resource = (name: string) => webview.asWebviewUri(vscode.Uri.joinPath(this.context.extensionUri, 'media', name));
    return `<!doctype html><html><head><meta charset="UTF-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src ${webview.cspSource}; script-src 'nonce-${nonce}';"><link rel="stylesheet" href="${resource('dashboard.css')}"></head><body data-layout="${layout}" data-initial-tab="${layout === 'sidebar' ? 'home' : this.panelTab}"><div id="app"></div><script nonce="${nonce}" src="${resource('dashboard.js')}"></script></body></html>`;
  }
  private dashboard(tab = 'trace') {
    this.panelTab = tab;
    if (this.panel) { this.panel.reveal(); void this.panel.webview.postMessage({ type: 'navigate', tab }); void this.refresh(); return; }
    const panel = vscode.window.createWebviewPanel('eureka.trajectory', 'Eureka · Lean workflows', vscode.ViewColumn.Beside, { enableScripts: true, localResourceRoots: [vscode.Uri.joinPath(this.context.extensionUri, 'media')], retainContextWhenHidden: true });
    this.panel = panel;
    panel.webview.onDidReceiveMessage(message => { void this.guard(() => this.message(message, panel.webview)); }, undefined, this.subscriptions);
    panel.webview.html = this.webviewHtml(panel.webview, 'editor');
    panel.onDidDispose(() => { this.panel = undefined; });
  }
  private async message(m: Data, origin?: vscode.Webview) {
    if (!m || typeof m !== 'object') return;
    if (m.type === 'ready') return this.refresh();
    if (m.type === 'openProofFile') {
      if (typeof m.root !== 'string' || typeof m.file !== 'string') throw new Error('Choose a configured proof file.');
      return this.openProofFile(m.root, m.file);
    }
    if (m.type === 'composeWorkflow') {
      if (!isWorkflow(m.workflow)) throw new Error('Choose a supported workflow.');
      this.selected = undefined; this.reviewSession = undefined; await this.refresh();
      this.navigate('task');
      for (const view of this.webviews()) void view.postMessage({ type: 'composeWorkflow', workflow: m.workflow });
      return;
    }
    if (m.type === 'select' && typeof m.id === 'string') return this.selectRun(m.id);
    if (m.type === 'historyQuery') {
      if (typeof m.query !== 'string' || m.query.length > 200 || typeof m.project !== 'string' || m.project.length > 4096 || !['all', 'active', 'pinned', 'completed', 'unfinished', 'failed', 'stopped', 'controller unavailable', 'imported'].includes(m.status) || !['newest', 'oldest'].includes(m.sort) || !Number.isSafeInteger(m.page) || m.page < 0) throw new Error('Invalid run history filter.');
      if (origin) this.historyFilters.set(origin, { query: m.query, project: m.project, status: m.status, sort: m.sort, page: m.page }); return this.refresh();
    }
    if (m.type === 'pinRun' && typeof m.id === 'string') { const run = this.runs.find(r => r.id === m.id); if (run) { run.pinned = !run.pinned; await this.saveRuns(); } return this.refresh(); }
    if (m.type === 'renameRun' && typeof m.id === 'string') return this.renameRun(m.id);
    if (m.type === 'deleteRuns') {
      if (!Array.isArray(m.ids) || m.ids.length > 1000 || !m.ids.every((id: unknown) => typeof id === 'string')) throw new Error('Invalid run selection.');
      return this.deleteRuns(m.ids);
    }
    if (m.type === 'filter' && typeof m.agent === 'string') { this.agentFilter = m.agent; this.pageSize = 100; return this.refresh(); }
    if (m.type === 'earlier') { this.pageSize = Math.min(TRACE_LIMITS.maxEvents, this.pageSize + 100); return this.refresh(); }
    if (m.type === 'previous') { const run = this.getRun(); if (run) { await this.reader(run).previousPage(); this.pageSize = 100; } return this.refresh(); }
    if (m.type === 'live') { const run = this.getRun(); if (run) this.reader(run).clearHistory(); this.pageSize = 100; return this.refresh(); }
    if (m.type === 'stop') return this.stop(this.selected);
    if (m.type === 'review') return this.openReview(typeof m.agentId === 'string' ? m.agentId : undefined);
    if (m.type === 'refreshReview') { const agent = this.reviewSession?.agentId; this.reviewSession = undefined; return this.openReview(agent); }
    if (m.type === 'accept') return this.acceptReview(m.reviewId, typeof m.file === 'string' ? m.file : undefined, m.all === true);
    if (m.type === 'undoReview') return this.undoReview(m.reviewId);
    if (m.type === 'discardChanges') return this.discardReview(m.reviewId);
    if (m.type === 'reviewFile' && this.reviewSession && this.reviewSession.id === m.reviewId && this.reviewSession.files.some(f => f.file === m.file)) { this.reviewSession.selectedFile = m.file; return this.refresh(); }
    if (m.type === 'openComparison') return this.openComparison(m.reviewId);
    if (m.type === 'openReviewedFile') return this.openReviewedFile(m.reviewId);
    if (m.type === 'discardReview' && this.reviewSession?.id === m.reviewId) { this.reviewSession = undefined; this.navigate('task'); return this.refresh(); }
    if (m.type === 'detail') return this.detail(m, origin);
    if (m.type === 'openEditor' && ['home', 'runs', 'task', 'trace', 'changes'].includes(m.tab)) return this.dashboard(m.tab);
    if (m.type === 'source') return this.openSource(m.file, m.line);
    if (m.type === 'problems') return this.showProblems();
    if (m.type === 'startTask') {
      if (!isWorkflow(m.workflow) || !['file', 'selection', 'files', 'project'].includes(m.scope) || typeof m.prompt !== 'string' || m.prompt.length > 32000) throw new Error('Choose a workflow, scope and a task of at most 32,000 characters.');
      try { await this.run(m.scope, undefined, { workflow: m.workflow, prompt: m.prompt, continueFrom: typeof m.continueFrom === 'string' ? m.continueFrom : undefined }); }
      finally { await origin?.postMessage({ type: 'taskReady' }); }
      return;
    }
    if (m.type === 'command') {
      if (['runFile', 'runProject', 'configureModel', 'openTrace', 'checkSetup', 'prepareProject', 'setup', 'openAssistant', 'newTask', 'openDashboard', 'autoformalizeNotes', 'browseRuns', 'switchRun', 'openHome', 'openProofFile'].includes(m.command)) return vscode.commands.executeCommand(`eureka.${m.command}`);
      if (m.command === 'settings') return vscode.commands.executeCommand('workbench.action.openSettings', 'eureka');
    }
    const run = this.getRun(); if (!run) return;
    if (m.type === 'log') return vscode.window.showTextDocument(vscode.Uri.file(await containedFile(run.directory, path.join(run.directory, 'run.log'))));
    if (m.type === 'raw') return vscode.window.showTextDocument(vscode.Uri.file(this.reader(run).file));
    if (m.type === 'record' && Number.isInteger(m.seq)) {
      const raw = await this.reader(run).rawEvent(m.seq);
      // Pretty-printing deeply nested untrusted JSON can amplify it to gigabytes.
      return this.showText(`record-${m.seq}.json`, JSON.stringify(raw), 'json');
    }
    if (m.type === 'reasoning' && Number.isInteger(m.seq)) {
      const raw = await this.reader(run).rawEvent(m.seq);
      const file = m.request ? raw.request : raw.response;
      if (typeof file !== 'string') throw new Error('This trace has no saved model artifact for that turn.');
      const text = await readArtifact(run.directory, file);
      const content = m.request ? text : reasoningText(JSON.parse(text)) || 'The saved response contains no provider-visible reasoning or summary. Encrypted or hidden reasoning cannot be displayed.';
      return this.showText(`turn-${m.seq}-${m.request ? 'request.json' : 'reasoning.txt'}`, content, m.request ? 'json' : 'plaintext');
    }
  }
  private async virtualDocument(name: string, text: string, language: string): Promise<vscode.Uri> {
    const uri = vscode.Uri.from({ scheme: 'eureka-record', path: `/${randomUUID()}/${name}` });
    this.virtual.set(uri.toString(), text);
    const doc = await vscode.workspace.openTextDocument(uri);
    await vscode.languages.setTextDocumentLanguage(doc, language);
    return uri;
  }
  private async showText(name: string, text: string, language: string) {
    await vscode.window.showTextDocument(await this.virtualDocument(name, text, language), { preview: true });
  }
  private async captureCompletedRun(run: Run) {
    const reader = this.reader(run); await reader.read();
    await this.captureReceipts(run); await this.saveRuns(); await this.refresh();
  }
  private async captureReceipts(run: Run) {
    if (!this.ownedRuns.has(run.id) || !run.root) return;
    let changed = false;
    for (const agent of this.reader(run).agents.values()) {
      if (!agent.candidate || !['verified', 'reported', 'finished', 'failed', 'rejected', 'not_submitted'].includes(agent.status) || run.receipts?.[agent.id]) continue;
      const sources = await Promise.all(run.files.map(async file => ({ file, text: await readArtifact(run.directory, run.files.length > 1 ? path.join(agent.candidate!, file) : agent.candidate!, 4 * 1024 * 1024) })));
      run.receipts ??= Object.create(null);
      run.receipts![agent.id] = candidateReceipt(agent.status, sources); changed = true;
    }
    if (changed) await this.saveRuns();
  }
  private async openTrace() {
    const picked = await vscode.window.showOpenDialog({ filters: { 'Eureka JSONL trace': ['jsonl'] }, canSelectMany: false });
    if (!picked?.[0]) return;
    const file = picked[0].fsPath;
    if (path.basename(file) !== 'trace.jsonl') {
      // Reader paths may have any filename; keep the actual selected file.
      const id = randomUUID(), run: Run = { id, directory: path.dirname(file), traceFile: file, workflow: 'saved trajectory', files: [], started: Date.now(), status: 'read only' };
      this.runs.unshift(run); this.readers.set(id, new TraceReader(file)); this.selected = id;
    } else {
      const directory = path.dirname(file), existing = this.runs.find(r => r.directory === directory);
      if (existing) this.selected = existing.id;
      else { const run: Run = { id: randomUUID(), directory, workflow: 'saved trajectory', files: [], started: Date.now(), status: 'read only' }; this.runs.unshift(run); this.selected = run.id; }
    }
    await this.saveRuns(); this.dashboard(); await this.refresh();
  }
  private async bestCandidate(run: Run, agentId?: string) {
    const reader = this.reader(run); await reader.read();
    const agents = [...reader.agents.values()].filter(a => a.candidate && !a.parent && a.role.toLowerCase() !== 'subagent');
    return (agentId && agents.find(a => a.id === agentId)) || agents.find(a => a.status === 'verified') || agents.find(a => a.id === 'attempt-000001') || agents[0];
  }
  private async openReview(agentId?: string) {
    const run = this.getRun(); if (!run?.root || !run.files.length) throw new Error('Choose a task started from this workspace to review its changes.');
    if (this.processes.has(run.id)) throw new Error('The task is still running. Stop it or wait for a saved result.');
    if (this.reviewSession?.runId === run.id && (!agentId || this.reviewSession.agentId === agentId)) { this.dashboard('changes'); return; }
    const agent = await this.bestCandidate(run, agentId);
    if (!agent?.candidate) throw new Error('This task has not saved a candidate. Open the run log for its result.');
    const files = await Promise.all(run.files.map(async file => {
      const candidate = await containedFile(run.directory, run.files.length > 1 ? path.join(agent.candidate!, file) : agent.candidate!);
      const isNew = !!run.newFiles?.includes(file);
      const original = await sourceTarget(run.root!, file, isNew);
      if (original !== path.join(await fs.realpath(run.root!), file)) throw new Error('A proof file path changed. Review it manually before applying source.');
      const workspacePath = path.join(run.root!, file);
      const doc = vscode.workspace.textDocuments.find(d => d.uri.scheme === 'file' && (d.uri.fsPath === original || d.uri.fsPath === workspacePath));
      const present = await exists(original);
      const before = doc?.getText() ?? (present ? await readArtifact(run.root!, original, 4 * 1024 * 1024) : '');
      const text = await readArtifact(run.directory, candidate, 4 * 1024 * 1024);
      const baseline = isNew ? '' : await readArtifact(run.directory, path.join(run.directory, 'template', file), 4 * 1024 * 1024);
      return { file, original, before, text, baseline, isNew, status: isNew && present && !run.accepted?.[file] ? 'conflict' as const : reviewStatus(before, text, baseline, doc?.isDirty), ...reviewDiff(before, text) };
    }));
    const verified = checkCandidateReceipt(run.receipts?.[agent.id], files) && agent.status === 'verified';
    if (run.dismissed) { run.dismissed = false; await this.saveRuns(); }
    this.reviewSession = { id: randomUUID(), runId: run.id, agentId: agent.id, agentLabel: agent.label, verified, files, selectedFile: files.find(f => f.status === 'pending')?.file ?? files[0].file, busy: false };
    this.dashboard('changes'); this.navigate('changes'); await this.refresh();
  }
  private currentReview(id: unknown): ReviewSession {
    const session = this.reviewSession;
    if (!session || session.id !== id || session.runId !== this.selected) throw new Error('This review is no longer current. Reopen the task’s changes.');
    return session;
  }
  private async discardReview(id: unknown) {
    const session = this.currentReview(id); if (session.busy) return;
    if (session.files.some(f => f.status === 'accepted' || f.status === 'unsaved')) throw new Error('Some changes are already in your editor. Use Undo accepted changes or the editor’s Undo to restore them.');
    const run = this.getRun()!; run.dismissed = true;
    this.reviewSession = undefined; await this.saveRuns(); this.navigate('task'); await this.refresh();
  }
  private async acceptReview(id: unknown, file?: string, all = false) {
    this.trusted(); const session = this.currentReview(id); if (session.busy) return;
    const run = this.getRun()!, targets = session.files.filter(f => (all || f.file === (file ?? session.selectedFile)) && ['pending', 'unsaved'].includes(f.status));
    if (!targets.length) return;
    session.busy = true; session.error = undefined; await this.refresh();
    try {
      const agent = this.reader(run).agents.get(session.agentId);
      if (!agent?.candidate) throw new Error('The saved candidate is no longer available.');
      const captured = await Promise.all(run.files.map(async name => ({ file: name, text: await readArtifact(run.directory, run.files.length > 1 ? path.join(agent.candidate!, name) : agent.candidate!, 4 * 1024 * 1024) })));
      checkCandidateReceipt(run.receipts?.[agent.id], captured);
      if (captured.some(f => sourceHash(f.text) !== sourceHash(session.files.find(s => s.file === f.file)!.text))) throw new Error('The candidate changed after this review opened. Reopen the review before accepting it.');
      const documents = await Promise.all(targets.map(async f => {
        const original = await sourceTarget(run.root!, f.file, f.isNew);
        if (original !== f.original) throw new Error('A proof path changed during review.');
        if (f.isNew && f.status === 'pending') { if (await exists(original)) throw new Error(`${f.file} was created while reviewing. Reopen the comparison.`); return undefined; }
        return vscode.workspace.openTextDocument(vscode.Uri.file(path.join(run.root!, f.file)));
      }));
      const edit = new vscode.WorkspaceEdit();
      for (let i = 0; i < targets.length; i++) {
        const doc = documents[i], f = targets[i];
        if (!doc) { const uri = vscode.Uri.file(path.join(run.root!, f.file)); edit.createFile(uri, { overwrite: false }); edit.insert(uri, new vscode.Position(0, 0), f.text); continue; }
        if (!unchangedSinceReview(doc.getText(), f) && !(f.status === 'unsaved' && sourceHash(doc.getText()) === sourceHash(f.text))) throw new Error(`${f.file} changed while you were reviewing. Reopen the review to compare the latest source.`);
        if (f.status === 'pending') edit.replace(doc.uri, new vscode.Range(doc.positionAt(0), doc.positionAt(doc.getText().length)), f.text);
      }
      if (edit.size && !(await vscode.workspace.applyEdit(edit))) throw new Error('VS Code could not apply the changes. Your editor contents were preserved.');
      for (let i = 0; i < targets.length; i++) {
        const f = targets[i], doc = documents[i] ?? await vscode.workspace.openTextDocument(vscode.Uri.file(path.join(run.root!, f.file))); f.status = 'unsaved';
        const expected = sourceHash(f.text);
        if (await doc.save()) {
          f.status = 'accepted';
          f.acceptedHere = !doc.isDirty && sourceHash(doc.getText()) === expected && f.before !== f.text;
          run.accepted ??= {}; delete run.accepted[f.file];
          if (f.acceptedHere) run.accepted[f.file] = expected;
          else if (sourceHash(doc.getText()) !== expected || doc.isDirty) session.error = `${f.file} changed during saving. Your latest contents are preserved; automatic undo is unavailable. Recheck the file with Lean.`;
        }
      }
      if (targets.some(f => f.status === 'unsaved')) session.error = 'The changes are in your editor, but a file could not be saved. Use Save in the editor to finish.';
      this.diagnostics.clear(); await this.saveRuns();
    } catch (error) { session.error = error instanceof Error ? error.message : String(error); }
    finally { session.busy = false; await this.refresh(); }
  }
  private async undoReview(id: unknown) {
    this.trusted(); const session = this.currentReview(id); if (session.busy) return;
    const run = this.getRun()!, targets = session.files.filter(f => f.status === 'accepted' && f.acceptedHere);
    if (!targets.length) return;
    session.busy = true; session.error = undefined; await this.refresh();
    try {
      const documents = await Promise.all(targets.map(async f => {
        const original = await sourceTarget(run.root!, f.file, f.isNew);
        if (original !== f.original) throw new Error('A proof path changed during review. Undo is disabled.');
        return vscode.workspace.openTextDocument(vscode.Uri.file(path.join(run.root!, f.file)));
      }));
      const edit = new vscode.WorkspaceEdit();
      for (let i = 0; i < targets.length; i++) {
        const doc = documents[i], f = targets[i];
        if (sourceHash(doc.getText()) !== run.accepted?.[f.file]) throw new Error(`${f.file} has newer edits. Use the editor’s Undo or merge manually to preserve them.`);
        if (f.isNew) edit.deleteFile(doc.uri);
        else edit.replace(doc.uri, new vscode.Range(doc.positionAt(0), doc.positionAt(doc.getText().length)), f.before);
      }
      if (!(await vscode.workspace.applyEdit(edit))) throw new Error('VS Code could not undo these changes.');
      for (let i = 0; i < targets.length; i++) {
        const doc = documents[i], f = targets[i]; f.acceptedHere = false; delete run.accepted?.[f.file];
        if (f.isNew) { f.status = 'pending'; continue; }
        if (!(await doc.save())) throw new Error(`The original source is restored in ${f.file}, but it could not be saved.`);
        f.status = reviewStatus(doc.getText(), f.text, f.baseline, doc.isDirty);
      }
      await this.saveRuns();
    } catch (error) { session.error = error instanceof Error ? error.message : String(error); }
    finally { session.busy = false; await this.refresh(); }
  }
  private async openComparison(id: unknown) {
    const session = this.currentReview(id), file = session.files.find(f => f.file === session.selectedFile)!;
    const before = await this.virtualDocument(`workspace-${reviewDocumentName(file.file)}`, file.before, 'plaintext');
    const after = await this.virtualDocument(`candidate-${reviewDocumentName(file.file)}`, file.text, 'plaintext');
    await vscode.commands.executeCommand('vscode.diff', before, after, `${file.file} · Eureka read-only comparison`, { preview: true });
  }
  private async openReviewedFile(id: unknown) {
    const session = this.currentReview(id), file = session.files.find(f => f.file === session.selectedFile)!;
    const run = this.getRun()!;
    const original = await containedFile(run.root!, path.join(run.root!, file.file));
    if (original !== file.original) throw new Error('A proof path changed during review.');
    await vscode.window.showTextDocument(vscode.Uri.file(path.join(run.root!, file.file)));
  }
  private async detail(m: Data, origin?: vscode.Webview) {
    const run = this.getRun(); if (!run || !Number.isInteger(m.seq) || !['answer', 'reasoning', 'request', 'tool', 'raw'].includes(m.kind)) return;
    const raw = await this.reader(run).rawEvent(m.seq);
    let text = '', title = '';
    if (m.kind === 'reasoning' || m.kind === 'request') {
      const file = m.kind === 'request' ? raw.request : raw.response;
      if (typeof file !== 'string') text = 'No saved model artifact is available for this turn.';
      else { const saved = await readArtifact(run.directory, file); text = m.kind === 'request' ? saved : reasoningText(JSON.parse(saved)) || 'The provider returned no visible reasoning or summary for this turn.'; }
      title = m.kind === 'request' ? 'Model request' : 'Provider-visible reasoning';
    } else if (m.kind === 'answer') { text = typeof raw.text === 'string' ? raw.text : 'No answer text was returned.'; title = 'Model answer'; }
    else if (m.kind === 'tool') { text = `Arguments\n${String(raw.arguments ?? '')}\n\nOutput\n${String(raw.output ?? 'This tool is still running.')}`; title = String(raw.name ?? 'Tool').slice(0, 128); }
    else { text = JSON.stringify(raw); title = 'Raw trace record'; }
    await origin?.postMessage({ type: 'detail', requestId: m.requestId, runId: run.id, seq: m.seq, title, text: text.slice(0, 64000), truncated: text.length > 64000 });
  }
  private async openSource(file: unknown, line: unknown) {
    const run = this.getRun(); if (!run?.root || typeof file !== 'string' || !run.files.includes(file)) throw new Error('This location is outside the task’s proof files.');
    const doc = await vscode.workspace.openTextDocument(vscode.Uri.file(await containedFile(run.root, path.join(run.root, file))));
    const row = Math.max(0, Math.min(doc.lineCount - 1, typeof line === 'number' && Number.isFinite(line) ? Math.floor(line) : 0));
    await vscode.window.showTextDocument(doc, { selection: new vscode.Range(row, 0, row, 0) });
  }
  private async showProblems() {
    const run = this.getRun(); if (!run?.root) return;
    const locations = new Map<string, vscode.Diagnostic[]>();
    for (const event of this.reader(run).visibleEvents) {
      const summary = event.data.summary, file = typeof summary?.path === 'string' ? summary.path.replace(/^\/work\//, '') : run.files[0];
      if (event.event !== 'tool' || event.data.name !== 'lean_sync' || !run.files.includes(file)) continue;
      locations.set(file, (Array.isArray(summary?.diagnostics) ? summary.diagnostics : []).slice(0, 20).map((d: Data) => {
        const line = typeof d.line === 'number' && Number.isFinite(d.line) ? Math.max(0, Math.min(1000000, Math.floor(d.line))) : 0;
        const diagnostic = new vscode.Diagnostic(new vscode.Range(line, 0, line, 0), `Candidate: ${String(d.message ?? '').slice(0, 2000)}`, d.severity === 'error' || d.severity === 1 ? vscode.DiagnosticSeverity.Error : vscode.DiagnosticSeverity.Warning);
        diagnostic.source = 'Eureka candidate'; return diagnostic;
      }));
    }
    this.diagnostics.clear(); for (const [file, diagnostics] of locations) this.diagnostics.set(vscode.Uri.file(path.join(run.root, file)), diagnostics);
    await vscode.commands.executeCommand('workbench.actions.view.problems');
  }
  private registerLanguageActions() {
    const selector: vscode.DocumentSelector = [{ scheme: 'file', pattern: '**/*.lean' }];
    this.subscriptions.push(vscode.languages.registerCodeActionsProvider(selector, {
      provideCodeActions: (document, range) => {
        if (!vscode.workspace.isTrusted) return [];
        const selected = range.isEmpty ? new vscode.Range(range.start.line, 0, range.start.line, document.lineAt(range.start.line).text.length) : range;
        return [['Prove', 'autoprove'], ['Explain', 'learn'], ['Refactor', 'refactor']].map(([title, workflow]) => {
          const action = new vscode.CodeAction(`Eureka: ${title} this Lean code`, vscode.CodeActionKind.RefactorRewrite);
          action.command = { command: 'eureka.runAtSelection', title: action.title, arguments: [document.uri, selected, workflow] }; return action;
        });
      },
    }, { providedCodeActionKinds: [vscode.CodeActionKind.RefactorRewrite] }));
    this.subscriptions.push(vscode.languages.registerCodeLensProvider(selector, {
      provideCodeLenses: async (document, token) => {
        if (!vscode.workspace.isTrusted || !vscode.workspace.getWorkspaceFolder(document.uri)) return [];
        const version = document.version;
        const symbols = await vscode.commands.executeCommand<(vscode.DocumentSymbol | vscode.SymbolInformation)[]>('vscode.executeDocumentSymbolProvider', document.uri);
        if (token.isCancellationRequested) return [];
        const lenses: vscode.CodeLens[] = [];
        const visit = (symbol: vscode.DocumentSymbol | vscode.SymbolInformation) => {
          const range = 'selectionRange' in symbol ? symbol.range : symbol.location.range;
          if (lenses.length < 900 && [vscode.SymbolKind.Function, vscode.SymbolKind.Method, vscode.SymbolKind.Constant].includes(symbol.kind)) {
            for (const [title, workflow] of [['Prove', 'autoprove'], ['Explain', 'learn'], ['Refactor', 'refactor']]) lenses.push(new vscode.CodeLens(new vscode.Range(range.start, range.start), { title: `Eureka: ${title}`, command: 'eureka.runAtSelection', arguments: [document.uri, range, workflow] }));
          }
          if ('children' in symbol) symbol.children.forEach(visit);
        };
        symbols?.forEach(visit);
        const supplemental = await leanLemmaRanges(document, token);
        for (const range of supplemental) {
          if (lenses.some(l => l.range.start.line === range.start.line)) continue;
          for (const [title, workflow] of [['Prove', 'autoprove'], ['Explain', 'learn'], ['Refactor', 'refactor']]) lenses.push(new vscode.CodeLens(new vscode.Range(range.start, range.start), { title: `Eureka: ${title}`, command: 'eureka.runAtSelection', arguments: [document.uri, range, workflow] }));
        }
        return token.isCancellationRequested || document.version !== version ? [] : lenses;
      },
    }));
  }
  private async refresh() {
    await this.historyReady;
    this.status.text = this.processes.size ? `$(sync~spin) Eureka · ${this.processes.size} running` : '$(sparkle) Eureka';
    if (this.leanEditor() || this.processes.size) this.status.show(); else this.status.hide();
    if ((!this.panel && !this.sidebar) || this.refreshing || this.disposed) return;
    this.refreshing = true;
    try {
      await this.pruneDeletedRuns();
      const history = (view: vscode.Webview) => ({ ...historyPage(this.runs, this.historyFilters.get(view) ?? defaultHistoryFilter(), new Set(this.processes.keys())), busy: this.deletingRuns });
      const run = this.getRun(), editor = this.leanEditor(), settings = this.settings(), keyEndpoint = keyId(settings.baseUrl);
      if (this.keyStatus?.endpoint !== keyEndpoint || this.keyStatus.noBearerAuth !== settings.noBearerAuth) this.keyStatus = { endpoint: keyEndpoint, noBearerAuth: settings.noBearerAuth, configured: settings.noBearerAuth || !!(await this.context.secrets.get(keyEndpoint)) };
      const base = {
        type: 'state', selected: run?.id ?? null, home: await this.homeContext(),
        context: { file: editor ? vscode.workspace.asRelativePath(editor.document.uri) : undefined, selection: editor && !editor.selection.isEmpty ? `${editor.selection.start.line + 1}–${editor.selection.end.line + 1}` : undefined, model: settings.model, connected: this.keyStatus.configured, runtimeReady: !!settings.harnessPath, trusted: vscode.workspace.isTrusted },
        workflows: workflows.map(([name, description]) => ({ name, description })),
      };
      if (!run) { void vscode.commands.executeCommand('setContext', 'eureka.reviewReady', false); for (const view of this.webviews()) await view.postMessage({ ...base, history: history(view), review: null }); return; }
      const reader = this.reader(run); await reader.read(); await this.captureReceipts(run);
      const turns = groupTurns(reader.visibleEvents).filter(tr => this.agentFilter === 'all' || tr.attempt === this.agentFilter);
      const agents = await Promise.all([...reader.agents.values()].map(async ({ artifacts: _artifacts, request, response: _response, candidate: _candidate, ...a }) => {
        let stream;
        if (a.phase === 'waiting for model' && typeof request === 'string') {
          try { stream = await streamPreview(await containedFile(run.directory, request.replace(/request-(\d+)\.json$/, 'stream-$1.jsonl'))); }
          catch { /* A stream may not exist yet or may be outside an imported run. */ }
        }
        return { ...a, stream, hasCandidate: !!_candidate };
      }));
      const review = this.reviewSession?.runId === run.id ? publicReview(this.reviewSession) : null;
      void vscode.commands.executeCommand('setContext', 'eureka.reviewReady', !!review && !review.busy && review.files.some(f => f.status === 'pending' || f.status === 'unsaved'));
      const state = { ...base,
        run: { title: runTitle(run), workflow: run.workflow, prompt: run.prompt, model: run.model, status: run.status, files: run.files, exitCode: run.exitCode, owned: this.processes.has(run.id), reviewable: !!run.root, imported: !run.root, parentRun: run.parentRun, noteSources: run.noteSources, dismissed: run.dismissed },
        review, agents, usage: reader.usage,
        malformed: reader.malformed, error: reader.error, droppedEvents: reader.droppedEvents, agentLimitReached: reader.agentLimitReached, historical: reader.historyActive, hasEarlier: reader.hasEarlier,
        turns: turns.slice(-this.pageSize), totalTurns: turns.length, filter: this.agentFilter, tools: reader.totalTools, events: reader.seq,
      };
      for (const view of this.webviews()) await view.postMessage({ ...state, history: history(view) });
    } finally { this.refreshing = false; }
  }
  async shutdown() {
    await this.historyReady;
    this.disposed = true; clearInterval(this.timer);
    const active = [...this.processes.values()];
    for (const [id, child] of this.processes) {
      const run = this.runs.find(r => r.id === id); if (run) run.status = 'stopping';
      stopController(child);
    }
    await Promise.race([Promise.all(active.map(child => new Promise<void>(resolve => child.once('close', () => resolve())))), new Promise<void>(resolve => setTimeout(resolve, 8000))]);
    await this.saveRuns(); this.dispose();
  }
  dispose() { clearInterval(this.timer); this.panel?.dispose(); for (const d of this.subscriptions) d.dispose(); this.output.dispose(); }
}
let instance: Eureka | undefined;
export function activate(context: vscode.ExtensionContext) { instance = new Eureka(context); context.subscriptions.push(instance); }
export async function deactivate() { await instance?.shutdown(); instance = undefined; }
