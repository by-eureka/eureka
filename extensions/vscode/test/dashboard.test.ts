import { test } from 'node:test';
import * as assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { JSDOM } from 'jsdom';
import { reviewState, workbenchState } from './fixtures';
function harness(tab = 'trace') {
  const dom = new JSDOM(`<body data-layout="editor" data-initial-tab="${tab}"><div id="app"></div></body>`, { runScripts: 'outside-only' });
  const messages: any[] = [];
  (dom.window as any).acquireVsCodeApi = () => ({ postMessage: (m: unknown) => messages.push(m), setState() {} });
  dom.window.eval(fs.readFileSync(path.resolve(__dirname, '../../media/dashboard.js'), 'utf8'));
  return { dom, messages, post: (data: any) => dom.window.dispatchEvent(new dom.window.MessageEvent('message', { data })) };
}
test('long traces stay collapsed and tool details render hostile text literally', () => {
  const { dom, messages, post } = harness(); const state = workbenchState(500); post(state);
  assert.equal(dom.window.document.querySelectorAll('.turn-row').length, 500);
  assert.equal(dom.window.document.querySelectorAll('.turn-children').length, 0);
  assert.equal(dom.window.document.querySelectorAll('.detail-text').length, 0);
  const first = dom.window.document.querySelector<HTMLButtonElement>('.turn-summary')!; first.click();
  assert.equal(dom.window.document.querySelectorAll('.turn-children').length, 1);
  const tool = dom.window.document.querySelector<HTMLButtonElement>('.turn-children .tool-row')!; tool.click();
  const request = messages.at(-1); assert.equal(request.type, 'detail'); assert.equal(request.kind, 'tool');
  const attack = '<img src=x onerror="window.pwned=true">';
  post({ type: 'detail', runId: state.selected, requestId: request.requestId, seq: request.seq, title: 'Tool output', text: attack });
  assert.equal(dom.window.document.querySelectorAll('img').length, 0); assert.equal((dom.window as any).pwned, undefined);
  assert.equal(dom.window.document.querySelector('.detail-text')?.textContent, attack);
  first.click(); assert.equal(dom.window.document.querySelectorAll('.turn-children').length, 0);
  dom.window.close();
});
test('trace filtering and background updates preserve the task draft and expansion state', () => {
  const { dom, post } = harness(); const state = workbenchState(120); post(state);
  const prompt = dom.window.document.getElementById('prompt') as HTMLTextAreaElement;
  prompt.value = 'Please explain this argument'; prompt.setSelectionRange(7, 14);
  (dom.window.document.querySelector('.turn-summary') as HTMLButtonElement).click();
  state.events++; post(state);
  assert.equal(prompt.value, 'Please explain this argument'); assert.equal(prompt.selectionStart, 7);
  assert.equal(dom.window.document.querySelectorAll('.turn-children').length, 1);
  const filter = dom.window.document.getElementById('trace-kind') as HTMLSelectElement; filter.value = 'edits'; filter.dispatchEvent(new dom.window.Event('change'));
  assert.equal(dom.window.document.querySelectorAll('.turn-row').length, Math.floor(120 / 9));
  dom.window.close();
});
test('review, accept/save, saved state and undo live in the same view', () => {
  const { dom, messages, post } = harness('changes'); const state = reviewState(); post(state);
  const accept = dom.window.document.getElementById('accept-file') as HTMLButtonElement;
  assert.equal(accept.textContent, 'Accept & save'); assert.equal(accept.hidden, false);
  assert.ok(dom.window.document.querySelectorAll('.diff-add').length > 0); accept.click();
  assert.equal(messages.at(-1).type, 'accept'); assert.equal(messages.at(-1).reviewId, 'review-1'); assert.equal(messages.at(-1).file, 'Demo.lean');
  state.review.files[0].status = 'accepted'; state.review.files[0].acceptedHere = true; state.review.selected.status = 'accepted'; post(state);
  assert.match(dom.window.document.getElementById('review-title')!.textContent!, /accepted/);
  assert.match(dom.window.document.getElementById('review-description')!.textContent!, /saved/);
  assert.equal(accept.hidden, true);
  const undo = dom.window.document.getElementById('undo-review') as HTMLButtonElement; assert.equal(undo.hidden, false); undo.click(); assert.equal(messages.at(-1).type, 'undoReview');
  dom.window.close();
});
test('the task composer submits a scoped request without losing it to a model configuration update', () => {
  const { dom, messages, post } = harness('task'); const state = workbenchState(1); state.selected = null; delete state.run; post(state);
  const prompt = dom.window.document.getElementById('prompt') as HTMLTextAreaElement;
  prompt.value = 'Prove commutativity'; prompt.dispatchEvent(new dom.window.Event('input'));
  post(state); assert.equal(prompt.value, 'Prove commutativity');
  dom.window.document.getElementById('composer')!.dispatchEvent(new dom.window.Event('submit', { cancelable: true }));
  assert.equal(messages.at(-1).type, 'startTask'); assert.equal(messages.at(-1).workflow, 'autoprove'); assert.equal(messages.at(-1).scope, 'file'); assert.equal(messages.at(-1).prompt, 'Prove commutativity');
  dom.window.close();
});
test('review discard preserves history access and keyboard tabs support arrow navigation', () => {
  const { dom, messages, post } = harness('changes'); const state = reviewState(); post(state);
  const discard = dom.window.document.getElementById('discard-changes') as HTMLButtonElement;
  assert.equal(discard.hidden, false); discard.click();
  assert.equal(messages.at(-1).type, 'discardChanges'); assert.equal(messages.at(-1).reviewId, 'review-1');
  state.review = null; state.run.dismissed = true; post(state); post({ type: 'navigate', tab: 'task' });
  assert.match(dom.window.document.getElementById('conversation')!.textContent!, /Candidate discarded.*Review again/);
  const tab = dom.window.document.querySelector('[data-tab="task"]') as HTMLButtonElement; tab.focus();
  tab.dispatchEvent(new dom.window.KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }));
  const trace = dom.window.document.querySelector('[data-tab="trace"]') as HTMLButtonElement;
  assert.equal(trace.getAttribute('aria-selected'), 'true'); assert.equal(dom.window.document.activeElement, trace);
  dom.window.close();
});
test('cancelled task setup reenables the composer without consuming the draft', () => {
  const { dom, post } = harness('task'); const state = workbenchState(1); state.selected = null; delete state.run; post(state);
  const prompt = dom.window.document.getElementById('prompt') as HTMLTextAreaElement;
  prompt.value = 'Keep this draft'; prompt.dispatchEvent(new dom.window.Event('input'));
  dom.window.document.getElementById('composer')!.dispatchEvent(new dom.window.Event('submit', { cancelable: true }));
  const send = dom.window.document.getElementById('send-task') as HTMLButtonElement; assert.equal(send.disabled, true);
  post({ type: 'taskReady' }); assert.equal(send.disabled, false); assert.equal(prompt.value, 'Keep this draft');
  dom.window.close();
});

test('run browser pages a large history and routes bulk deletion, pins and rename without opening trajectories', async () => {
  const { historyPage, defaultHistoryFilter } = await import('../src/runHistory');
  const { dom, messages, post } = harness('runs'), state = workbenchState(1);
  const runs = Array.from({ length: 1500 }, (_, i) => ({ id: `run-${i}`, directory: '/storage', root: '/mathlib', files: ['Demo.lean'], workflow: 'autoprove', started: i, status: 'completed', title: i === 1499 ? '<img src=x onerror=evil()>' : `Proof ${i}` }));
  state.history = historyPage(runs, defaultHistoryFilter(), new Set(['run-1498'])); post(state);
  const doc = dom.window.document;
  assert.equal(doc.querySelectorAll('.history-row').length, 50); assert.equal(doc.querySelector('#sessions'), null); assert.equal(doc.querySelectorAll('img').length, 0);
  assert.equal(doc.getElementById('composer')!.hidden, true);
  const active = doc.querySelector('[data-run-id="run-1498"]')!;
  assert.equal(active.querySelector<HTMLInputElement>('input')!.disabled, true); assert.equal(active.querySelector<HTMLButtonElement>('[data-history-focus$=":delete"]')!.disabled, true);
  doc.querySelector<HTMLButtonElement>('[data-history-focus="run-1499:pin"]')!.click(); assert.equal(messages.at(-1).type, 'pinRun');
  doc.querySelector<HTMLButtonElement>('[data-history-focus="run-1499:rename"]')!.click(); assert.equal(messages.at(-1).type, 'renameRun');
  doc.querySelector<HTMLInputElement>('#history-select-page')!.click();
  doc.querySelector<HTMLButtonElement>('#history-delete-selected')!.click(); assert.equal(messages.at(-1).type, 'deleteRuns'); assert.equal(messages.at(-1).ids.length, 49); assert.ok(!messages.at(-1).ids.includes('run-1498'));
  doc.querySelector<HTMLButtonElement>('#history-next')!.click(); assert.equal(messages.at(-1).type, 'historyQuery'); assert.equal(messages.at(-1).page, 1);
  state.history = historyPage(runs, { ...defaultHistoryFilter(), page: 1 }, new Set()); post(state);
  assert.equal(doc.querySelectorAll('.history-row').length, 50); assert.equal(doc.getElementById('history-selection-count')!.textContent, '49 selected');
  post({ type: 'historyDeleted', ids: ['run-1499'] }); assert.equal(doc.getElementById('history-selection-count')!.textContent, '48 selected');
  dom.window.close();
});
test('history search filters the full collection and background updates preserve focus, scroll and draft', async () => {
  const { historyPage, defaultHistoryFilter } = await import('../src/runHistory');
  const { dom, messages, post } = harness('runs'), state = workbenchState(1), doc = dom.window.document;
  const runs = [{ id: 'r', directory: '/storage', root: '/aeneas', files: ['Specs.lean'], workflow: 'autoprove', started: 1, status: 'completed', title: 'Prove spec_12' }];
  state.history = historyPage(runs, defaultHistoryFilter(), new Set()); post(state);
  const prompt = doc.getElementById('prompt') as HTMLTextAreaElement; prompt.value = 'Keep this draft';
  const search = doc.getElementById('history-search') as HTMLInputElement;
  search.value = 'spec_12'; search.focus(); search.dispatchEvent(new dom.window.Event('input'));
  await new Promise(resolve => setTimeout(resolve, 180)); assert.equal(messages.at(-1).query, 'spec_12'); assert.equal(messages.at(-1).page, 0);
  state.history = historyPage(runs, { ...defaultHistoryFilter(), query: search.value }, new Set()); post(state);
  const scroll = doc.getElementById('history-scroll')!; scroll.scrollTop = 200;
  state.events++; post(state); assert.equal(doc.activeElement, search); assert.equal(scroll.scrollTop, 200); assert.equal(prompt.value, 'Keep this draft');
  const filter = doc.getElementById('history-status') as HTMLSelectElement; filter.value = 'failed'; filter.dispatchEvent(new dom.window.Event('change'));
  assert.equal(messages.at(-1).status, 'failed');
  state.history = historyPage(runs, { ...defaultHistoryFilter(), query: search.value, status: 'failed' }, new Set()); post(state);
  assert.equal(doc.getElementById('history-empty')!.hidden, false); assert.equal(doc.getElementById('history-empty-title')!.textContent, 'No matching runs');
  dom.window.close();
});

test('home explains proof scope and offers explicit navigation without starting a model call', () => {
  const { dom, messages, post } = harness('home'), state = workbenchState(1), doc = dom.window.document;
  state.home = { projects: [{ root: '/demo', files: ['Demo.lean'] }, { root: '/demo/datasets/stochbench/q38', files: ['Proofs/Solution.lean'] }], project: { root: '/demo', name: 'demo', file: 'datasets/stochbench/Q38.lean', files: ['Demo.lean'], toolchain: 'v4.35.0', configured: false }, recent: [{ id: 'last', title: '<img src=x> Prove q38', project: 'q38', started: 1, status: 'running', active: true }] };
  post(state);
  assert.equal(doc.getElementById('home-view')!.hidden, false); assert.equal(doc.getElementById('composer')!.hidden, true);
  assert.match(doc.getElementById('home-project-hint')!.textContent!, /outside the proof scope/);
  assert.match(doc.getElementById('home-runtime-status')!.textContent!, /Configured/); assert.ok(!doc.getElementById('home-runtime-status')!.textContent!.includes('Verified'));
  assert.equal(doc.querySelectorAll('.home-workflow').length, 6); assert.equal(doc.querySelectorAll('img').length, 0);
  doc.getElementById('home-choose-file')!.click(); assert.equal(messages.at(-1).command, 'openProofFile');
  doc.querySelector<HTMLButtonElement>('.home-workflow[data-workflow="autoprove"]')!.click(); assert.equal(messages.at(-1).type, 'composeWorkflow'); assert.ok(!messages.some(m => m.type === 'startTask'));
  doc.querySelector<HTMLButtonElement>('.home-recent-run')!.click(); assert.equal(messages.at(-1).type, 'select'); assert.equal(messages.at(-1).id, 'last');
  post({ type: 'scopeMismatch', message: 'Open the configured solution.' }); doc.getElementById('error-open-proof')!.click(); assert.equal(messages.at(-1).command, 'openProofFile');
  dom.window.close();
});
test('home workflow drafts preserve existing instructions and untrusted setup controls are disabled', () => {
  const { dom, messages, post } = harness('home'), state = workbenchState(1), doc = dom.window.document;
  state.selected = null; delete state.run; state.context.trusted = false; post(state);
  assert.equal(doc.querySelector<HTMLButtonElement>('#home-choose-file')!.disabled, true); assert.equal(doc.querySelector<HTMLButtonElement>('.home-workflow')!.disabled, true);
  const prompt = doc.getElementById('prompt') as HTMLTextAreaElement; prompt.value = 'Keep my argument';
  post({ type: 'composeWorkflow', workflow: 'formalize' }); assert.equal(prompt.value, 'Keep my argument'); assert.equal(doc.getElementById('task-view')!.hidden, false); assert.equal(doc.activeElement, prompt);
  assert.ok(!messages.some(m => m.type === 'startTask'));
  dom.window.close();
});
