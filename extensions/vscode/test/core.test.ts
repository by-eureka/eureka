import { test } from 'node:test';
import * as assert from 'node:assert/strict';
import * as fs from 'node:fs/promises';
import * as path from 'node:path';
import * as os from 'node:os';
import { once } from 'node:events';
import { buildInvocation, controllerEnv, endpoint, keyId, RunSettings } from '../src/invocation';
import { launchController } from '../src/controller';
import { containedFile, relativeLeanPath } from '../src/paths';
import { ProjectSpec, snapshotProject, projectSpec } from '../src/project';
import { groupTurns, reasoningText, streamPreview, TraceReader } from '../src/trace';

async function temp(t: { after: (f: () => Promise<void>) => void }) {
  const root = await fs.mkdtemp(path.join(os.tmpdir(), 'eureka-vscode-test-'));
  t.after(() => fs.rm(root, { recursive: true, force: true })); return root;
}
const event = (event: string, fields = {}) => ({ ts_ms: 100, attempt: 'a', event, ...fields });

test('tailing retries split UTF-8 records exactly once and survives truncation/replacement', async t => {
  const root = await temp(t), file = path.join(root, 'trace.jsonl'), reader = new TraceReader(file);
  const line = Buffer.from(JSON.stringify(event('model', { text: '∀ ε > 0', turn: 1, usage: { input_tokens: 10, cached_input_tokens: 4, output_tokens: 5, reasoning_tokens: 2 } })) + '\n');
  const split = line.indexOf(Buffer.from('∀')) + 1;
  await fs.writeFile(file, line.subarray(0, split)); await reader.read(); assert.equal(reader.events.length, 0);
  await fs.appendFile(file, line.subarray(split)); await reader.read(); await reader.read();
  assert.equal(reader.events.length, 1); assert.equal(reader.events[0].data.text, '∀ ε > 0'); assert.equal(reader.usage.input_tokens, 10);
  await fs.appendFile(file, JSON.stringify(event('run_end', { attempt: 'harness', usage: { input_tokens: 10 } })) + '\nnull\n[]\ninvalid\n'); await reader.read();
  assert.equal(reader.usage.input_tokens, 10); assert.equal(reader.malformed, 3);
  await fs.writeFile(file, JSON.stringify(event('attempt_start', { label: 'fresh' })) + '\n'); await reader.read();
  assert.equal(reader.events.length, 1); assert.equal(reader.agents.get('a')?.label, 'fresh'); assert.equal(reader.usage.input_tokens, 0);
  await fs.rename(file, file + '.old'); await fs.writeFile(file, JSON.stringify(event('attempt_end', { status: 'reported' })) + '\n'); await reader.read();
  assert.equal(reader.agents.get('a')?.status, 'reported'); assert.equal((await reader.rawEvent(1)).status, 'reported');
});

test('turns pair calls by agent and call id, fold wait polls, and do not label helper finishes as verified', () => {
  const reader = new TraceReader('unused');
  for (const e of [event('attempt_start', { role: 'Lead' }), event('model_start', { turn: 1 }), event('tool_start', { call_id: 'same', name: 'shell', arguments: '{}' }),
    event('attempt_start', { attempt: 'b', role: 'Subagent' }), event('child_spawn', { child: 'b', label: 'lemma' }),
    event('tool_start', { attempt: 'b', call_id: 'same', name: 'lean_check', arguments: '{}' }), event('tool', { attempt: 'b', call_id: 'same', name: 'lean_check', output: '[{"success":true}]', arguments: '{}' }),
    event('tool', { call_id: 'same', name: 'shell', output: '--- exit status: 0 ---', arguments: '{}' }),
    event('tool_start', { call_id: 'wait', name: 'wait_subagents' }), event('tool', { call_id: 'wait', name: 'wait_subagents', ms: 12 }), event('attempt_end', { attempt: 'b', status: 'finished' }),
    event('compaction_model', { usage: { input_tokens: 3, output_tokens: 2 } })]) reader.consume(e);
  const turns = groupTurns(reader.events), lead = turns.find(t => t.attempt === 'a' && t.n === 1)!;
  assert.equal(lead.calls[0].end?.data.name, 'shell'); assert.equal(lead.waits, 1); assert.equal(lead.waitMs, 12);
  assert.equal(reader.agents.get('b')?.parent, 'a'); assert.equal(reader.agents.get('b')?.status, 'finished'); assert.equal(reader.usage.input_tokens, 3);
  assert.equal(turns.find(t => t.attempt === 'b')?.calls[0].end?.data.summary.succeeded, 1);
});

test('reasoning extraction handles raw text and provider summaries without exposing encrypted state', () => {
  assert.equal(reasoningText({ items: [{ type: 'reasoning', content: [{ type: 'reasoning_text', text: 'visible' }], summary: [{ text: 'summary' }], encrypted_content: 'opaque' }, { type: 'message', content: [{ text: 'answer' }] }] }), 'visible\nsummary');
  assert.equal(reasoningText({ items: [{ type: 'reasoning', encrypted_content: 'secret' }] }), '');
});

const settings: RunSettings = { harnessPath: '/harness path', packagesPath: '/packages', image: 'eureka-lean:dev', baseUrl: 'https://api.example/v1', model: 'model', noBearerAuth: false, logprobs: true, maxTurns: 20, maxOutputTokens: 100, agents: 1, memoryMiB: 512, cpus: 1, effort: 'high' };
test('unlimited turns use an explicit harness capability and retain the per-response reasoning allowance', () => {
  const args = buildInvocation({ ...settings, maxTurns: 0, maxOutputTokens: 300000, effort: 'max' }, '/run', 'autoprove', 'Prove').args;
  assert.ok(args.includes('--unlimited-turns')); assert.ok(!args.includes('--max-turns'));
  assert.equal(args[args.indexOf('--max-output-tokens') + 1], '300000');
  assert.equal(args[args.indexOf('--effort') + 1], 'max'); assert.ok(args.includes('--dont-give-up'));
  const bounded = buildInvocation(settings, '/run', 'autoprove', 'Prove').args;
  assert.equal(bounded[bounded.indexOf('--max-turns') + 1], '20'); assert.ok(!bounded.includes('--unlimited-turns'));
  for (const maxTurns of [-1, 1.5, Infinity, Number.MAX_SAFE_INTEGER + 1]) assert.throws(() => buildInvocation({ ...settings, maxTurns }, '/run', 'autoprove', 'Prove'), /maxTurns/);
});
test('credentials are endpoint-scoped and controller-only; invocation preserves literal shell characters', () => {
  const prompt = 'prove `x`; $(touch /tmp/must-not-exist)', invocation = buildInvocation(settings, '/run path', 'prove', prompt);
  assert.ok(invocation.args.includes(prompt)); assert.ok(invocation.args.includes('--logprobs=true'));
  assert.equal(invocation.args[invocation.args.indexOf('--network') + 1], 'none');
  const env = controllerEnv('selected', { OPENAI_API_KEY: 'other', ANTHROPIC_API_KEY: 'another', DEEPSEEK_API_KEY: 'old', PATH: '/bin', HOME: '/home/test' });
  assert.equal(env.DEEPSEEK_API_KEY, 'selected'); assert.equal(env.OPENAI_API_KEY, undefined); assert.equal(env.ANTHROPIC_API_KEY, undefined);
  assert.ok(!invocation.args.includes('selected'));
  assert.equal(keyId('https://api.example/v1/'), keyId('https://api.example/v1'));
  assert.notEqual(keyId('https://api.example/v1'), keyId('https://elsewhere.example/v1'));
  for (const url of ['https://key@api.example', 'https://api.example?key=secret', 'file:///tmp', 'https://api.example/v1/responses']) assert.throws(() => endpoint(url));
});

const spec: ProjectSpec = { prepared: false, files: ['Demo/Basic.lean', 'Demo/Main.lean'], verification: {
  challenge_module: 'EurekaVSCode.Challenge', solution_module: 'EurekaVSCode.Solution', theorem_names: ['Demo.main'], permitted_axioms: ['propext', 'Quot.sound', 'Classical.choice'],
} };
async function project(root: string, toolchain = 'leanprover/lean4:v4.35.0') {
  await fs.mkdir(path.join(root, 'Demo'), { recursive: true });
  for (const [name, content] of Object.entries({ 'lean-toolchain': toolchain, 'lake-manifest.json': '{"packages":[]}', 'lakefile.toml': 'name = "demo"\n[[lean_lib]]\nname = "Demo"\n', 'Demo/Basic.lean': 'def base := 1', 'Demo/Main.lean': 'import Demo.Basic\ntheorem Demo.main : base = 1 := by sorry\n' })) await fs.writeFile(path.join(root, name), content);
}
test('project snapshot preserves toolchain and build pins, freezes challenge, and narrows only edit scope', async t => {
  const root = await temp(t), source = path.join(root, 'source'), dest = path.join(root, 'snapshot'); await project(source);
  await fs.mkdir(path.join(source, '.secrets')); await fs.writeFile(path.join(source, '.secrets', 'key'), 'private');
  await fs.writeFile(path.join(source, 'credentials.json'), 'private'); await fs.writeFile(path.join(source, '.env'), 'private');
  await fs.writeFile(path.join(source, 'config.json'), '{"unrelated_project_setting":true}');
  assert.equal(await projectSpec(source), undefined);
  await snapshotProject(source, dest, spec, ['Demo/Main.lean']);
  assert.equal(await fs.readFile(path.join(dest, 'lean-toolchain'), 'utf8'), 'leanprover/lean4:v4.35.0');
  assert.equal(await fs.readFile(path.join(dest, 'lake-manifest.json'), 'utf8'), '{"packages":[]}');
  assert.equal(await fs.readFile(path.join(dest, 'proof-files.json'), 'utf8'), '[\n  "Demo/Main.lean"\n]\n');
  assert.match(await fs.readFile(path.join(dest, 'EurekaVSCode/Challenge.lean'), 'utf8'), /import «Demo».«Basic»/);
  assert.ok(!(await fs.readdir(dest)).includes('credentials.json')); assert.ok(!(await fs.readdir(dest)).includes('.secrets'));
  assert.equal((await projectSpec(dest))?.verification.theorem_names[0], 'Demo.main');
  assert.ok(!(await fs.readdir(source)).includes('EurekaVSCode'));
  await assert.rejects(snapshotProject(source, path.join(root, 'bad-scope'), spec, ['Elsewhere.lean']), /scope/);
});
test('old toolchains and symlink sources/artifacts fail closed', async t => {
  const root = await temp(t), source = path.join(root, 'source'); await project(source, 'leanprover/lean4:v4.34.0');
  await assert.rejects(snapshotProject(source, path.join(root, 'old'), spec, spec.files), /4.35/);
  await fs.writeFile(path.join(source, 'lean-toolchain'), 'leanprover/lean4:v4.35.0');
  const external = path.join(root, 'external.lean'); await fs.writeFile(external, 'outside'); await fs.symlink(external, path.join(source, 'Link.lean'));
  await assert.rejects(snapshotProject(source, path.join(root, 'symlink'), spec, spec.files), /Symlink/);
  await assert.rejects(containedFile(source, path.join(source, 'Link.lean')), /outside/);
  for (const file of ['../Secret.lean', '/Secret.lean', 'a/../B.lean', 'a\\B.lean', 'lakefile.lean']) assert.throws(() => relativeLeanPath(file));
});

test('controller runs argv literally and SIGTERM lets it save its candidate and cleanup marker', { timeout: 10000 }, async t => {
  const root = await temp(t), fake = path.join(root, 'fake-harness');
  await fs.writeFile(fake, `#!${process.execPath}\nconst fs = require('node:fs'); const path = require('node:path');\nfs.writeFileSync(path.join(process.cwd(), 'argv.json'), JSON.stringify(process.argv.slice(2)));\nconsole.log('ready');\nprocess.on('SIGTERM', () => { fs.writeFileSync(path.join(process.cwd(), 'candidate.lean'), 'saved'); fs.writeFileSync(path.join(process.cwd(), 'cleaned'), 'yes'); process.exit(0); });\nfs.writeFileSync(path.join(process.cwd(), 'ready'), 'yes');\nsetInterval(() => {}, 100);\n`, { mode: 0o700 });
  const prompt = 'literal $(echo dangerous) `command` ; value';
  const invocation = buildInvocation(settings, root, 'draft', prompt); invocation.executable = fake; invocation.cwd = root;
  const child = launchController(invocation, root, 'never-in-argv');
  t.after(() => { if (child.exitCode === null) child.kill('SIGKILL'); });
  await once(child, 'spawn');
  for (let n = 0; n < 100; n++) { if (await fs.access(path.join(root, 'ready')).then(() => true, () => false)) break; await new Promise(r => setTimeout(r, 10)); }
  const args = JSON.parse(await fs.readFile(path.join(root, 'argv.json'), 'utf8'));
  assert.ok(args.includes(prompt)); assert.ok(!args.includes('never-in-argv'));
  const closed = once(child, 'close'); child.kill('SIGTERM'); const [code] = await closed; assert.equal(code, 0);
  assert.equal(await fs.readFile(path.join(root, 'candidate.lean'), 'utf8'), 'saved'); assert.equal(await fs.readFile(path.join(root, 'cleaned'), 'utf8'), 'yes');
  assert.match(await fs.readFile(path.join(root, 'run.log'), 'utf8'), /ready/);
});

 test('live streaming uses provider SSE captures and tolerates a partial final line', async t => {
  const root = await temp(t), file = path.join(root, 'stream.jsonl');
  await fs.writeFile(file, JSON.stringify({data: JSON.stringify({type: 'response.reasoning_text.delta', delta: 'visible thought'})}) + '\n' + '{"data":');
  const preview = await streamPreview(file);
  assert.equal(preview.text, 'visible thought'); assert.equal(preview.kind, 'provider-visible reasoning');
 });
