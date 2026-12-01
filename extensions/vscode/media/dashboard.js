/* Trace strings enter the DOM through textContent, never HTML. */
(() => {
  const vscode = acquireVsCodeApi();
  const send = (type, fields = {}) => vscode.postMessage({ type, ...fields });
  const el = (tag, text, cls) => { const n = document.createElement(tag); if (text != null) n.textContent = String(text); if (cls) n.className = cls; return n; };
  const button = (label, type, fields, cls) => { const b = el('button', label, cls); b.addEventListener('click', () => send(type, fields)); return b; };
  const number = n => Number(n || 0).toLocaleString();
  const clock = t => new Date(t).toLocaleTimeString();
  const expanded = new Set();
  let signature = '', visible = '';
  document.querySelectorAll('[data-command]').forEach(b => b.addEventListener('click', () => send('command', { command: b.dataset.command })));
  const details = (label, text, key) => {
    const d = el('details'); d.open = expanded.has(key); d.append(el('summary', label), el('pre', text));
    d.addEventListener('toggle', () => d.open ? expanded.add(key) : expanded.delete(key)); return d;
  };
  const action = (node, label, type, fields) => node.append(button(label, type, fields, 'subtle'));
  function usageChart(turns) {
    const box = el('div', null, 'chart'); box.append(el('h2', 'Output tokens per model turn'));
    const ns = 'http://www.w3.org/2000/svg', svg = document.createElementNS(ns, 'svg');
    svg.setAttribute('viewBox', '0 0 800 95'); svg.setAttribute('role', 'img'); svg.setAttribute('aria-label', 'Output and reasoning tokens by model turn. Reasoning is included in output.');
    const points = turns.filter(t => t.model).slice(-100), max = Math.max(1, ...points.map(t => t.model.data.usage?.output_tokens || 0)), width = 800 / Math.max(points.length, 1);
    points.forEach((t, i) => {
      const u = t.model.data.usage || {};
      for (const [value, cls] of [[u.output_tokens, 'output-bar'], [u.reasoning_tokens, 'reasoning-bar']]) {
        const rect = document.createElementNS(ns, 'rect'), height = Math.min(80, (value || 0) / max * 80);
        for (const [k, v] of Object.entries({ x: i * width, y: 80 - height, width: Math.max(1, width - 2), height, class: cls })) rect.setAttribute(k, String(v));
        const title = document.createElementNS(ns, 'title'); title.textContent = `${t.attempt} · turn ${t.n}: ${number(u.output_tokens)} output (${number(u.reasoning_tokens)} reasoning)`; rect.append(title); svg.append(rect);
      }
    });
    box.append(svg, el('div', 'Output · reasoning included (brighter overlay). Cached tokens are included in input.', 'hint')); return box;
  }
  function tool(call, turn) {
    const e = call.end || call.start, d = e?.data || {}, s = d.summary, row = el('div', null, 'tool'), top = el('div', null, 'tool-title');
    top.append(el('strong', call.name), el('span', call.end ? d.error ? 'error' : 'returned' : 'running', d.error ? 'bad' : 'hint')); row.append(top);
    if (s) {
      let label = '';
      if (call.name === 'lean_check') label = `${s.succeeded}/${s.total} Lean commands succeeded`;
      else if (call.name === 'lean_sync') label = `${s.errors} errors · ${s.warnings} warnings · ${s.path || ''}`;
      else if (call.name === 'shell') label = `${s.command || ''}${s.exit == null ? '' : ` · exit ${s.exit}`}`;
      else if (call.name === 'apply_patch') label = `${(s.paths || []).join(', ')} · +${s.added} −${s.removed} lines`;
      else if (call.name === 'write_file') label = `${s.path || ''} · ${s.lines} lines · ${s.sorries} sorries`;
      if (label) row.append(el('p', label, 'hint'));
    }
    row.append(details('Arguments', call.start?.data?.arguments || d.arguments || '', `${turn.key}:${e.seq}:args`));
    if (call.end) row.append(details(`Output${d.ms == null ? '' : ` · ${number(d.ms)} ms`}`, d.output ?? JSON.stringify(d, null, 2), `${turn.key}:${e.seq}:out`));
    action(row, 'Full record', 'record', { seq: e.seq }); return row;
  }
  function render(state) {
    const content = document.getElementById('content'), runs = document.getElementById('runs'); runs.replaceChildren();
    for (const run of state.runs || []) {
      const b = button('', 'select', { id: run.id }, `run ${run.id === state.selected ? 'selected' : ''}`);
      b.append(el('strong', run.workflow), el('span', `${clock(run.started)} · ${run.status}`, 'hint'), el('span', run.model || '', 'hint')); runs.append(b);
    }
    if (!state.run) { content.replaceChildren(el('h1', 'Your Lean project, your model.'), el('p', 'Run a workflow from a Lean file or open a saved JSONL trajectory. Configure a separate Linux harness and matching Docker runtime in Settings.')); return; }
    const next = JSON.stringify([state.selected, state.run.status, state.events, state.malformed, state.error, state.filter, state.turns.length, state.run.owned, state.historical, state.turns[0]?.key, state.agents.map(a => a.stream)]);
    if (next === signature) return; signature = next;
    if (visible !== state.selected) { expanded.clear(); visible = state.selected; }
    content.replaceChildren();
    const top = el('div', null, 'run-header'); top.append(el('h1', state.run.workflow), el('span', state.run.status, 'badge'));
    content.append(top, el('p', state.run.files?.join(' · ') || 'Saved trajectory', 'hint'));
    if (state.run.imported) content.append(el('p', 'Imported trace: status labels are unauthenticated claims from this file.', 'notice'));
    if (state.droppedEvents || state.agentLimitReached) content.append(el('p', 'The live view keeps a bounded window and up to 128 agent summaries. Use earlier trace pages or Raw JSONL for the complete history.', 'hint'));
    const toolbar = el('div', null, 'actions');
    if (state.run.owned) toolbar.append(button(state.run.status === 'stopping' ? 'Saving candidate…' : 'Stop & save candidate', 'stop'));
    if (state.run.reviewable && !state.run.owned) toolbar.append(button('Review candidate diff', 'review'), button('Apply candidate…', 'apply'));
    action(toolbar, 'Raw JSONL', 'raw'); if (state.run.reviewable) action(toolbar, 'Run log', 'log'); content.append(toolbar);
    if (state.error || state.malformed) content.append(el('p', state.error || `${state.malformed} malformed or oversized records skipped. Partial lines are retried when complete.`, 'notice'));
    const u = state.usage || {}, metrics = el('div', null, 'metrics');
    for (const [label, value] of [['input tokens', u.input_tokens], ['cached input', u.cached_input_tokens], ['output tokens', u.output_tokens], ['reasoning tokens', u.reasoning_tokens], ['tool calls', state.tools]]) {
      const m = el('div'); m.append(el('strong', number(value)), el('span', label, 'hint')); metrics.append(m);
    }
    content.append(metrics);
    const agents = el('div', null, 'agents');
    for (const a of state.agents || []) {
      const card = el('div', null, `agent ${a.status === 'verified' ? 'verified' : ''}`);
      card.append(el('strong', `${a.parent ? '↳ ' : ''}${a.label}`), el('span', `${a.role} · turn ${a.turns}`, 'hint'), el('span', a.phase));
      if (a.parent) card.append(el('span', `parent: ${a.parent}`, 'hint'));
      if (a.status === 'verified') card.append(el('span', state.run.imported ? 'Trace reports verified (unauthenticated)' : 'Attempt recorded as verified', state.run.imported ? 'notice' : 'good'));
      else if (['reported', 'finished', 'rejected', 'failed', 'not_submitted'].includes(a.status)) card.append(el('span', a.status === 'reported' ? 'Report · not certified' : 'Candidate not certified', 'notice'));
      if (a.note) card.append(details('Report / handoff', a.note, `note:${a.id}`)); agents.append(card);
      if (a.stream?.text) card.append(el('span', `Streaming ${a.stream.kind}`, 'hint'), el('pre', a.stream.text));
    }
    content.append(agents);
    if (state.turns.some(t => t.model)) content.append(usageChart(state.turns));
    const controls = el('div', null, 'timeline-controls'); controls.append(el('h2', `Trajectory · ${state.totalTurns} turns / groups`));
    const filter = el('select'); filter.setAttribute('aria-label', 'Filter trajectory by agent');
    for (const [value, label] of [['all', 'All agents'], ...(state.agents || []).map(a => [a.id, a.label])]) { const o = el('option', label); o.value = value; filter.append(o); }
    filter.value = state.filter; filter.addEventListener('change', () => send('filter', { agent: filter.value })); controls.append(filter); content.append(controls);
    if (state.hasEarlier) content.append(button('Earlier trace page', 'previous'));
    if (state.historical) content.append(button('Return to live trace', 'live'));
    if (state.totalTurns > state.turns.length) content.append(button(`Show earlier turns (${state.totalTurns - state.turns.length} remaining)`, 'earlier'));
    if (!state.turns.length) content.append(el('p', 'Waiting for trace events. Check the run log if startup fails.', 'hint'));
    for (const tr of state.turns) {
      const card = el('article', null, 'turn'), title = el('div', null, 'turn-title');
      title.append(el('strong', `${tr.attempt} · ${tr.n ? `turn ${tr.n}` : 'setup'}`), el('span', clock(tr.ts), 'hint')); card.append(title);
      if (tr.model) {
        const d = tr.model.data, usage = d.usage;
        if (usage) card.append(el('p', `${number(usage.input_tokens)} in · ${number(usage.output_tokens)} out · ${number(d.ms)} ms${d.incomplete ? ' · incomplete response' : ''}`, 'hint'));
        if (d.text) card.append(el('pre', d.text, 'answer'));
        const actions = el('div', null, 'actions');
        action(actions, 'Provider-visible reasoning', 'reasoning', { seq: tr.model.seq });
        action(actions, 'Model request', 'reasoning', { seq: tr.model.seq, request: true });
        action(actions, 'Full model event', 'record', { seq: tr.model.seq }); card.append(actions);
      } else if (tr.n) card.append(el('p', 'No completed model response recorded for this turn.', 'hint'));
      for (const mark of tr.marks) card.append(details(mark.event.replaceAll('_', ' '), JSON.stringify(mark.data, null, 2), `mark:${mark.seq}`));
      if (tr.spawned.length) card.append(el('p', `Spawned: ${tr.spawned.join(', ')}`, 'hint'));
      if (tr.waits) card.append(el('p', `${tr.waits} subagent wait polls · ${number(tr.waitMs)} ms`, 'hint'));
      for (const call of tr.calls) card.append(tool(call, tr)); content.append(card);
    }
  }
  window.addEventListener('message', e => { if (e.data?.type === 'state') render(e.data); }); send('ready');
})();
