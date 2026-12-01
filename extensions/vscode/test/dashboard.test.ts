import { test } from 'node:test';
import * as assert from 'node:assert/strict';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { JSDOM } from 'jsdom';

test('dashboard renders trace content literally, requests reasoning by event id, and updates live previews', () => {
  const dom = new JSDOM('<div id="runs"></div><section id="content"></section>', { runScripts: 'outside-only' });
  const messages: any[] = [];
  (dom.window as any).acquireVsCodeApi = () => ({ postMessage: (m: unknown) => messages.push(m) });
  dom.window.eval(fs.readFileSync(path.resolve(__dirname, '../../media/dashboard.js'), 'utf8'));
  const attack = '<img src=x onerror="window.pwned=true">';
  const state = { type: 'state', selected: 'r', runs: [{ id: 'r', workflow: 'prove', started: 100, status: 'running' }], run: { workflow: 'prove', status: 'running', owned: true, files: ['Demo.lean'] },
    events: 2, malformed: 0, usage: { input_tokens: 3, output_tokens: 2 }, tools: 0, totalTurns: 1, filter: 'all',
    agents: [{ id: 'a', label: attack, role: 'Lead', status: 'unfinished', turns: 1, phase: 'waiting for model', stream: { kind: 'provider-visible reasoning', text: 'first delta' } }],
    turns: [{ key: 'a#1', attempt: 'a', n: 1, ts: 100, calls: [], marks: [], spawned: [], waits: 0, model: { seq: 2, data: { text: attack, usage: { input_tokens: 3, output_tokens: 2 } } } }] };
  const post = () => dom.window.dispatchEvent(new dom.window.MessageEvent('message', { data: state }));
  post();
  assert.equal(dom.window.document.querySelectorAll('img').length, 0); assert.equal((dom.window as any).pwned, undefined);
  assert.ok(dom.window.document.body.textContent?.includes(attack)); assert.ok(dom.window.document.body.textContent?.includes('first delta'));
  const reasoning = [...dom.window.document.querySelectorAll('button')].find(b => b.textContent === 'Provider-visible reasoning')!;
  reasoning.click(); assert.equal(messages.at(-1).type, 'reasoning'); assert.equal(messages.at(-1).seq, 2);
  state.agents[0].stream.text = 'next delta'; post(); assert.ok(dom.window.document.body.textContent?.includes('next delta'));
  dom.window.close();
});
