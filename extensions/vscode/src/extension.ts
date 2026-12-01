import * as vscode from 'vscode';
import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import { randomUUID } from 'node:crypto';
import { execFile, ChildProcess } from 'node:child_process';
import { promisify } from 'node:util';
import { buildInvocation, controllerEnv, endpoint, keyId, RunSettings } from './invocation';
import { launchController } from './controller';
import { CandidateReceipt, candidateReceipt, checkCandidateReceipt, reviewDocumentName } from './candidate';
import { containedFile, inside, readArtifact } from './paths';
import { exists, leanFiles, projectSpec, ProjectSpec, snapshotProject } from './project';
import { Data, groupTurns, reasoningText, streamPreview, TRACE_LIMITS, TraceReader } from './trace';
import { workflows } from './workflows';
import { compatibleProject, installProfile, RuntimeLock, setupPlatform } from './setup';

interface Run {
  id: string; directory: string; root?: string; files: string[]; workflow: string; model?: string;
  started: number; status: string; exitCode?: number | null; traceFile?: string; controllerPid?: number; receipts?: Record<string, CandidateReceipt>;
}
const runCommand = promisify(execFile);
class Eureka implements vscode.Disposable {
  private panel?: vscode.WebviewPanel;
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
  constructor(private context: vscode.ExtensionContext) {
    this.runs = context.globalState.get<Run[]>('runs', []).map(r => ({ ...r, status: ['running', 'starting', 'stopping'].includes(r.status) ? 'controller unavailable' : r.status }));
    this.selected = this.runs[0]?.id;
    this.subscriptions.push(vscode.workspace.onDidCloseTextDocument(doc => { if (doc.uri.scheme === 'eureka-record') this.virtual.delete(doc.uri.toString()); }));
    this.subscriptions.push(vscode.workspace.registerTextDocumentContentProvider('eureka-record', { provideTextDocumentContent: uri => this.virtual.get(uri.toString()) ?? '' }));
    const register = (name: string, fn: (...args: any[]) => unknown) => this.subscriptions.push(vscode.commands.registerCommand(`eureka.${name}`, (...args: any[]) => this.guard(() => fn(...args))));
    register('runFile', () => this.run('file'));
    register('runSelection', () => this.run('selection'));
    register('runFiles', (uri?: vscode.Uri, uris?: vscode.Uri[]) => this.run('files', uris?.length ? uris : uri ? [uri] : undefined));
    register('runProject', () => this.run('project'));
    register('prepareProject', () => this.prepare());
    register('configureModel', () => this.configureModel());
    register('clearKey', async () => { await context.secrets.delete(keyId(this.settings().baseUrl)); void vscode.window.showInformationMessage('Removed the saved API key for this endpoint.'); });
    register('openDashboard', () => this.dashboard());
    register('openTrace', () => this.openTrace());
    register('stop', () => this.stop());
    register('checkSetup', () => this.checkSetup());
    register('setup', () => this.setup());
    this.timer = setInterval(() => { void this.guard(() => this.refresh()); }, 1500);
  }
  private async guard(fn: () => unknown) {
    try { await fn(); } catch (e) { void vscode.window.showErrorMessage(`Eureka: ${e instanceof Error ? e.message : String(e)}`); }
  }
  private trusted() { if (!vscode.workspace.isTrusted) throw new Error('Trust the workspace before running the harness or applying a candidate.'); }
  private settings(root?: string): RunSettings {
    const c = vscode.workspace.getConfiguration('eureka', root ? vscode.Uri.file(root) : undefined);
    return Object.fromEntries(['harnessPath', 'packagesPath', 'image', 'baseUrl', 'model', 'noBearerAuth', 'logprobs', 'maxTurns', 'maxOutputTokens', 'agents', 'memoryMiB', 'cpus', 'effort'].map(k => [k, c.get(k)])) as unknown as RunSettings;
  }
  private async saveRuns() { await this.context.globalState.update('runs', this.runs.slice(0, 100)); }
  private getRun() { return this.runs.find(r => r.id === this.selected); }
  private reader(run: Run) {
    let reader = this.readers.get(run.id);
    if (!reader) { if (this.readers.size >= 2) { const old = [...this.readers.keys()].find(id => id !== this.selected); if (old) this.readers.delete(old); } reader = new TraceReader(run.traceFile ?? path.join(run.directory, 'trace.jsonl')); this.readers.set(run.id, reader); }
    return reader;
  }
  private async root(uris?: vscode.Uri[]): Promise<string | undefined> {
    const editorUri = vscode.window.activeTextEditor?.document.uri;
    let uri = uris?.[0] ?? (editorUri?.scheme === 'file' && editorUri.fsPath.endsWith('.lean') ? editorUri : undefined);
    if (!uri) {
      const folder = vscode.workspace.workspaceFolders?.length === 1 ? vscode.workspace.workspaceFolders[0] : await vscode.window.showWorkspaceFolderPick();
      uri = folder?.uri;
    }
    if (!uri || uri.scheme !== 'file') throw new Error('Open a local Lake project first.');
    const folder = vscode.workspace.getWorkspaceFolder(uri);
    if (!folder) throw new Error('Choose files inside an open workspace folder.');
    let dir = (await fs.stat(uri.fsPath)).isDirectory() ? uri.fsPath : path.dirname(uri.fsPath);
    while (dir === folder.uri.fsPath || inside(folder.uri.fsPath, dir)) {
      if (await exists(path.join(dir, 'lean-toolchain'))) return dir;
      const parent = path.dirname(dir); if (parent === dir) break; dir = parent;
    }
    throw new Error('No lean-toolchain found above the selected file inside this workspace.');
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
  private async runtime(settings: RunSettings) {
    if (process.platform !== 'linux') throw new Error(setupPlatform(process.platform).title);
    if (!path.isAbsolute(settings.harnessPath)) throw new Error('Set eureka.harnessPath to the absolute path of a separate built dev checkout.');
    await fs.access(path.join(settings.harnessPath, 'harness/target/debug/harness'), fs.constants.X_OK);
    await fs.access(path.join(settings.harnessPath, 'lean-beam/skills/lean-beam/SKILL.md'));
    await fs.access(settings.packagesPath || path.join(settings.harnessPath, 'lean-packages-dev'));
    const env = controllerEnv(undefined);
    for (const [cmd, args] of [['elan', ['--version']], ['bwrap', ['--version']], ['systemd-run', ['--user', '--wait', '--pipe', '--quiet', 'true']], ['docker', ['info', '--format', '{{.ServerVersion}}']]] as [string, string[]][]) {
      try { await runCommand(cmd, args, { env, timeout: 15000 }); } catch { throw new Error(`${cmd} is unavailable or not ready on this extension host. See the runtime setup guide.`); }
    }
    try { await runCommand('docker', ['image', 'inspect', settings.image], { env, timeout: 15000 }); }
    catch { throw new Error(`Docker image ${settings.image} is missing. Build a runtime matching this project's compiler.`); }
  }
  private async checkSetup() {
    this.trusted();
    if (!this.settings().harnessPath) {
      await this.setup(); return;
    }
    await vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title: 'Checking Eureka runtime' }, () => this.runtime(this.settings()));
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
    const profile = installProfile(this.context.globalStorageUri.fsPath, lock);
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
      const ready = JSON.parse(await fs.readFile(path.join(profile.root, 'ready.json'), 'utf8'));
      if (ready.revision !== lock.harnessRevision || ready.source !== profile.source || ready.packages !== profile.packages || ready.image !== profile.image) throw new Error('Setup completion record does not match the selected runtime.');
      const config = vscode.workspace.getConfiguration('eureka');
      for (const [key, value] of Object.entries({ harnessPath: profile.source, packagesPath: profile.packages, image: profile.image })) await config.update(key, value, vscode.ConfigurationTarget.Global);
      await this.runtime(this.settings());
      void vscode.window.showInformationMessage('Eureka runtime is ready. The installer checked Docker bind mounts and the independent verifier without a model call. Configure your model and choose a Lean workflow.');
      return true;
    } finally { completion?.dispose(); this.settingUp = false; }
  }
  private async run(scope: 'file' | 'selection' | 'files' | 'project', uris?: vscode.Uri[]) {
    this.trusted();
    if (this.launching) throw new Error('Another run is being configured. Finish or dismiss its prompts first.');
    this.launching = true;
    try {
      const editor = vscode.window.activeTextEditor;
      const root = await this.root(uris); if (!root) return;
      if (!this.settings(root).harnessPath && !(await this.setup())) return;
      const settings = this.settings(root);
      await vscode.window.withProgress({ location: vscode.ProgressLocation.Notification, title: 'Checking Eureka runtime' }, () => this.runtime(settings));
      const workflow = await vscode.window.showQuickPick(workflows.map(([label, description]) => ({ label, description })), { title: 'Eureka: choose a workflow' });
      if (!workflow) return;
      let spec = await projectSpec(root);
      if (!spec) spec = await this.prepare(root);
      if (!spec) return;
      let files: string[];
      if (scope === 'project') files = spec.files;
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
      if (files.some(f => !spec.files.includes(f))) throw new Error('The selected files are outside the configured proof scope. Use “Eureka: Configure Project Proof Targets”.');
      let refute: string | undefined;
      if (workflow.label === 'disprove') {
        refute = await vscode.window.showQuickPick(spec.verification.theorem_names, { title: 'Eureka: theorem to refute' });
        if (!refute) return;
      }
      const prompt = await vscode.window.showInputBox({ title: `Eureka: ${workflow.label}`, prompt: `Instructions for ${files.join(', ')}. Results are saved for review.`, placeHolder: 'Describe the mathematical task or leave empty for the workflow default.' });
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
      try { await snapshotProject(root, path.join(directory, 'template'), spec, files); }
      catch (e) { await fs.rm(directory, { recursive: true, force: true }); throw e; }
      const invocation = buildInvocation(settings, directory, workflow.label, task, refute);
      const run: Run = { id, directory, root, files, workflow: workflow.label, model: settings.model, started: Date.now(), status: 'starting' };
      await fs.writeFile(path.join(directory, 'run.json'), JSON.stringify(run, null, 2), { mode: 0o600 });
      const child = launchController(invocation, directory, key);
      this.runs.unshift(run); this.selected = id; this.pageSize = 100; this.agentFilter = 'all';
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
        if (!this.disposed) void vscode.window.showInformationMessage(`Eureka ${workflow.label}: ${run.status}. Open the trajectory to inspect results.`);
      });
      await this.saveRuns(); this.dashboard();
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
    run.status = 'stopping'; child.kill('SIGTERM'); await this.saveRuns(); await this.refresh();
  }
  private dashboard() {
    if (this.panel) { this.panel.reveal(); return; }
    const panel = vscode.window.createWebviewPanel('eureka.trajectory', 'Eureka · Lean workflows', vscode.ViewColumn.Beside, { enableScripts: true, localResourceRoots: [vscode.Uri.joinPath(this.context.extensionUri, 'media')], retainContextWhenHidden: true });
    this.panel = panel;
    const nonce = randomUUID().replaceAll('-', '');
    const resource = (name: string) => panel.webview.asWebviewUri(vscode.Uri.joinPath(this.context.extensionUri, 'media', name));
    panel.webview.html = `<!doctype html><html><head><meta charset="UTF-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src ${panel.webview.cspSource}; script-src 'nonce-${nonce}';"><link rel="stylesheet" href="${resource('dashboard.css')}"></head><body><header><div class="brand">EUREKA <span>Lean workflows</span></div><div class="actions"><button data-command="setup">Set up runtime</button><button data-command="runFile">Run file</button><button data-command="runProject">Run project</button><button data-command="configureModel">Model &amp; key</button><button data-command="openTrace">Open trajectory</button><button data-command="settings">Settings</button></div></header><main><aside><h2>Runs</h2><div id="runs"></div><p class="hint">Agents run in Docker. Model requests use your configured API. Files change only when you apply a candidate.</p></aside><section id="content"><p>Start a workflow from a Lean file, or open a saved trajectory.</p></section></main><script nonce="${nonce}" src="${resource('dashboard.js')}"></script></body></html>`;
    panel.webview.onDidReceiveMessage(message => { void this.guard(() => this.message(message)); }, undefined, this.subscriptions);
    panel.onDidDispose(() => { this.panel = undefined; });
  }
  private async message(m: Data) {
    if (!m || typeof m !== 'object') return;
    if (m.type === 'ready') return this.refresh();
    if (m.type === 'select' && this.runs.some(r => r.id === m.id)) { this.selected = m.id; this.pageSize = 100; this.agentFilter = 'all'; return this.refresh(); }
    if (m.type === 'filter' && typeof m.agent === 'string') { this.agentFilter = m.agent; this.pageSize = 100; return this.refresh(); }
    if (m.type === 'earlier') { this.pageSize = Math.min(TRACE_LIMITS.maxEvents, this.pageSize + 100); return this.refresh(); }
    if (m.type === 'previous') { const run = this.getRun(); if (run) { await this.reader(run).previousPage(); this.pageSize = 100; } return this.refresh(); }
    if (m.type === 'live') { const run = this.getRun(); if (run) this.reader(run).clearHistory(); this.pageSize = 100; return this.refresh(); }
    if (m.type === 'stop') return this.stop(this.selected);
    if (m.type === 'review') return this.candidate(false);
    if (m.type === 'apply') return this.candidate(true);
    if (m.type === 'command') {
      if (['runFile', 'runProject', 'configureModel', 'openTrace', 'checkSetup', 'prepareProject', 'setup'].includes(m.command)) return vscode.commands.executeCommand(`eureka.${m.command}`);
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
    this.dashboard(); await this.refresh();
  }
  private async candidate(apply: boolean) {
    const run = this.getRun(); if (!run?.root || !run.files.length) throw new Error('Candidate review is available for runs started from this extension.');
    if (this.processes.has(run.id)) throw new Error('Wait for the run to finish saving candidates.');
    if (apply) this.trusted();
    const agents = [...this.reader(run).agents.values()].filter(a => a.candidate && !a.parent && a.role.toLowerCase() !== 'subagent');
    const picked = await vscode.window.showQuickPick(agents.map(a => ({ label: a.label, description: a.status === 'verified' ? 'Attempt verified; captured artifact integrity will be checked' : `${a.status} · not certified`, agent: a })), { title: apply ? 'Apply to your trusted Lean project (local Lean tooling may execute accepted source)' : 'Eureka: review candidate as plain text' });
    if (!picked?.agent.candidate) return;
    const a = picked.agent, multi = run.files.length > 1;
    const sources = await Promise.all(run.files.map(async file => {
      const artifact = multi ? path.join(a.candidate!, file) : a.candidate!;
      const candidate = await containedFile(run.directory, artifact);
      const original = await containedFile(run.root!, path.join(run.root!, file));
      if (original !== path.join(await fs.realpath(run.root!), file)) throw new Error('A proof target path now contains a symlink. Review and merge manually.');
      return { file, candidate, original, text: await readArtifact(run.directory, candidate, 4 * 1024 * 1024), baseline: await readArtifact(run.directory, path.join(run.directory, 'template', file), 4 * 1024 * 1024) };
    }));
    const intactVerifiedArtifact = checkCandidateReceipt(run.receipts?.[a.id], sources) && a.status === 'verified';
    if (!apply) {
      // Never open generated Lean as a .lean document: the host Lean extension
      // may execute top-level code during elaboration, even in a read-only diff.
      for (const f of sources) {
        const before = await readArtifact(run.root!, f.original, 4 * 1024 * 1024);
        const left = await this.virtualDocument(`workspace-${reviewDocumentName(f.file)}`, before, 'plaintext');
        const right = await this.virtualDocument(`candidate-${reviewDocumentName(f.file)}`, f.text, 'plaintext');
        await vscode.commands.executeCommand('vscode.diff', left, right, `${f.file} · ${intactVerifiedArtifact ? 'matches captured verified attempt' : 'not certified'}`, { preview: false });
      }
      return;
    }
    const documents = await Promise.all(sources.map(f => vscode.workspace.openTextDocument(vscode.Uri.file(f.original))));
    for (let i = 0; i < sources.length; i++) {
      if (documents[i].getText() !== sources[i].baseline) throw new Error(`${sources[i].file} changed since this run started. Review and merge its diff manually.`);
    }
    const edit = new vscode.WorkspaceEdit();
    for (let i = 0; i < sources.length; i++) {
      const doc = documents[i];
      edit.replace(doc.uri, new vscode.Range(doc.positionAt(0), doc.positionAt(doc.getText().length)), sources[i].text);
    }
    if (!(await vscode.workspace.applyEdit(edit))) throw new Error('VS Code could not apply the candidate.');
    void vscode.window.showInformationMessage(`Applied ${sources.length} file(s) as undoable editor changes. ${intactVerifiedArtifact ? 'Source matches the artifact captured from the verified attempt; check again if project dependencies changed.' : 'This candidate is not certified; review it and check it with Lean.'}`);
  }
  private async refresh() {
    if (!this.panel || this.refreshing || this.disposed) return;
    this.refreshing = true;
    try {
      const run = this.getRun();
      if (!run) { await this.panel.webview.postMessage({ type: 'state', runs: this.runs, selected: null }); return; }
      const reader = this.reader(run); await reader.read(); await this.captureReceipts(run);
      const turns = groupTurns(reader.visibleEvents).filter(tr => this.agentFilter === 'all' || tr.attempt === this.agentFilter);
      const agents = await Promise.all([...reader.agents.values()].map(async ({ artifacts: _artifacts, request, response: _response, candidate: _candidate, ...a }) => {
        let stream;
        if (a.phase === 'waiting for model' && typeof request === 'string') {
          try { stream = await streamPreview(await containedFile(run.directory, request.replace(/request-(\d+)\.json$/, 'stream-$1.jsonl'))); }
          catch { /* A stream may not exist yet or may be outside an imported run. */ }
        }
        return { ...a, stream };
      }));
      await this.panel.webview.postMessage({ type: 'state', runs: this.runs.map(r => ({ id: r.id, workflow: r.workflow, model: r.model, started: r.started, status: r.status })), selected: run.id,
        run: { workflow: run.workflow, model: run.model, status: run.status, files: run.files, exitCode: run.exitCode, owned: this.processes.has(run.id), reviewable: !!run.root, imported: !run.root },
        agents, usage: reader.usage,
        malformed: reader.malformed, error: reader.error, droppedEvents: reader.droppedEvents, agentLimitReached: reader.agentLimitReached, historical: reader.historyActive, hasEarlier: reader.hasEarlier, turns: turns.slice(-this.pageSize), totalTurns: turns.length, filter: this.agentFilter,
        tools: reader.totalTools, events: reader.seq });
    } finally { this.refreshing = false; }
  }
  async shutdown() {
    this.disposed = true; clearInterval(this.timer);
    const active = [...this.processes.values()];
    for (const [id, child] of this.processes) {
      const run = this.runs.find(r => r.id === id); if (run) run.status = 'stopping';
      child.kill('SIGTERM');
    }
    await Promise.race([Promise.all(active.map(child => new Promise<void>(resolve => child.once('close', () => resolve())))), new Promise<void>(resolve => setTimeout(resolve, 8000))]);
    await this.saveRuns(); this.dispose();
  }
  dispose() { clearInterval(this.timer); this.panel?.dispose(); for (const d of this.subscriptions) d.dispose(); this.output.dispose(); }
}
let instance: Eureka | undefined;
export function activate(context: vscode.ExtensionContext) { instance = new Eureka(context); context.subscriptions.push(instance); }
export async function deactivate() { await instance?.shutdown(); instance = undefined; }
