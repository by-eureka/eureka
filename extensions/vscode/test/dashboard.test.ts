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
