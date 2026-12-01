/* All provider/source text is rendered literally. No remote assets or HTML rendering. */
(() => {
  const vscode = acquireVsCodeApi();
  const remembered = vscode.getState?.() || {};
  const sidebar = document.body.dataset.layout === 'sidebar';
  const ui = { tab: remembered.tab || document.body.dataset.initialTab || 'home', query: '', kind: 'all', expanded: new Set(), follow: true, selectedTurn: '', detail: null, pending: false, continueFrom: false };
  const checkedRuns = new Set();
  let historyTimer, historySignature = '', projectSignature = '';
  const historyFilter = { query: '', status: 'all', project: '', sort: 'newest', page: 0 };
  let homeSignature = '';
  let state = null, taskSignature = '', traceSignature = '', reviewSignature = '', detailRequest = 0;
  const send = (type, fields = {}) => vscode.postMessage({ type, ...fields });
  const el = (tag, text, cls) => { const n = document.createElement(tag); if (text != null) n.textContent = String(text); if (cls) n.className = cls; return n; };
  const $ = id => document.getElementById(id);
  const text = (id, value) => { if ($(id).textContent !== String(value ?? '')) $(id).textContent = String(value ?? ''); };
  const number = value => Number(value || 0).toLocaleString();
  const compact = value => Number(value || 0) >= 1000 ? `${(Number(value) / 1000).toFixed(1)}k` : number(value);
  const time = value => new Date(value).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  const persist = () => vscode.setState?.({ tab: ui.tab, draft: $('prompt').value, workflow: $('workflow').value, scope: $('scope').value });
  const iconPaths = { home: 'M2 7 8 2l6 5M4 6v8h3v-4h2v4h3V6', book: 'M2 3h5l1 1 1-1h5v10H9l-1 1-1-1H2V3ZM8 4v10', sparkle: 'M8 1 6 6 1 8l5 2 2 5 2-5 5-2-5-2-2-5Z', code: 'm5 4-4 4 4 4M11 4l4 4-4 4M9 2 7 14', plus: 'M8 2v12M2 8h12', arrow: 'M8 13V3M3.5 7.5 8 3l4.5 4.5', close: 'm4 4 8 8M12 4l-8 8', expand: 'm3 6 5 5 5-5', right: 'm6 3 5 5-5 5', check: 'm3 8 3 3 7-7', stop: 'M4 4h8v8H4z', search: 'M11 7a4 4 0 1 1-8 0 4 4 0 0 1 8 0Zm-1 3 4 4', external: 'M9 2h5v5M14 2 7 9M6 3H2v11h11v-4', refresh: 'M13 6a5 5 0 1 0 0 5M13 2v4H9', trash: 'M3 4h10M6 4V2h4v2M4 4l1 10h6l1-10M7 6v6M9 6v6', rename: 'm3 10 7-7 3 3-7 7-4 1 1-4ZM9 4l3 3' };
  function icon(name) {
    const ns = 'http://www.w3.org/2000/svg', svg = document.createElementNS(ns, 'svg'), p = document.createElementNS(ns, 'path');
    svg.setAttribute('viewBox', '0 0 16 16'); svg.setAttribute('aria-hidden', 'true'); svg.classList.add('icon');
    p.setAttribute('d', iconPaths[name] || iconPaths.right); p.setAttribute('fill', 'none'); p.setAttribute('stroke', 'currentColor'); p.setAttribute('stroke-width', '1.4'); p.setAttribute('stroke-linecap', 'round'); p.setAttribute('stroke-linejoin', 'round'); svg.append(p); return svg;
  }
  function button(label, action, cls = 'button secondary') { const b = el('button', label, cls); b.type = 'button'; b.addEventListener('click', action); return b; }
  function iconButton(label, name, action) { const b = button('', action, 'icon-button'); b.append(icon(name)); b.title = label; b.setAttribute('aria-label', label); return b; }
  const badge = (label, tone = '') => el('span', label, `badge ${tone}`);
  function disclosure(label, content, key, cls = '') {
    const d = el('details', null, cls), summary = el('summary', label); d.append(summary); d.open = ui.expanded.has(key);
    d.append(typeof content === 'string' ? el('pre', content) : content);
    d.addEventListener('toggle', () => d.open ? ui.expanded.add(key) : ui.expanded.delete(key)); return d;
  }
  function chooseTab(tab) {
    if (!['home', 'runs', 'task', 'trace', 'changes'].includes(tab)) return;
    ui.tab = tab; persist(); taskSignature = ''; traceSignature = ''; reviewSignature = '';
    render();
  }
  function ask(workflow, prompt) { $('workflow').value = workflow; $('prompt').value = prompt; $('prompt').focus(); updateComposer(); persist(); }
  const app = $('app') || document.body.appendChild(el('div')); app.id = 'app';
  // This template is static. Runtime data is assigned with textContent below.
  app.innerHTML = `<div class="workbench">
    <header class="session-bar"><button id="home-brand" class="brand-mark" aria-label="Eureka home" title="Eureka home">ε</button><button id="browse-runs" class="text-button history-toggle" title="Browse saved runs">Runs <span id="history-count"></span></button><span id="session-label" class="session-label">New task</span><button id="new-task" class="icon-button" aria-label="New task" title="New task"></button><details class="menu"><summary aria-label="More Eureka actions" title="More actions">···</summary><div class="menu-items"><button data-command="setup">Set up runtime</button><button data-command="configureModel">Configure model</button><button data-command="autoformalizeNotes">Autoformalize notes…</button><button data-command="prepareProject">Project proof targets</button><button data-command="openTrace">Open saved trajectory</button><button data-command="settings">Settings</button></div></details></header>
    <div class="task-heading"><div class="heading-copy"><h1 id="task-title">New task</h1><div id="task-meta" class="muted"></div></div><span id="run-status" class="badge"></span><button id="stop-task" class="icon-button" aria-label="Stop and save progress" title="Stop and save progress"></button></div>
    <nav class="tabs" role="tablist" aria-label="Eureka views"><button data-tab="home" role="tab" aria-controls="home-view">Home</button><button data-tab="runs" role="tab" aria-controls="runs-view">Runs</button><button data-tab="task" role="tab" aria-controls="task-view">Task</button><button data-tab="trace" role="tab" aria-controls="trace-view">Trace <span id="trace-count"></span></button><button data-tab="changes" role="tab" aria-controls="changes-view">Changes <span id="changes-count"></span></button><button id="expand-editor" class="icon-button tab-action" aria-label="Open in editor" title="Open in editor"></button></nav>
    <div id="error-banner" class="error-banner" role="alert" hidden><span id="error-text"></span><button id="error-open-proof" class="text-button" hidden>Choose proof file</button><button id="dismiss-error" class="icon-button" aria-label="Dismiss error">×</button></div>
    <div class="views">
      <section id="home-view" class="view" hidden><div id="home-scroll" class="scroll home-scroll"><div class="home-content">
        <header class="home-hero"><span class="home-mark" aria-hidden="true">ε</span><div><h1>Eureka</h1><p>Explore an idea. Build a proof.</p></div><button id="home-active" class="text-button home-active" hidden></button></header>
        <section class="home-project" aria-label="Current project"><div class="home-section-heading"><h2>Your workspace</h2><button id="home-choose-file" class="text-button">Choose proof file…</button></div><div class="home-project-line"><strong id="home-project-name">Open a Lean project</strong><span id="home-toolchain" class="badge" hidden></span></div><p id="home-project-file" class="muted"></p><p id="home-project-hint" class="home-project-hint"></p><div id="home-proof-files" class="home-proof-files"></div><div id="home-project-count" class="muted"></div></section>
        <div class="home-columns"><section class="home-start" aria-labelledby="home-start-heading"><div class="home-section-heading"><h2 id="home-start-heading">What would you like to do?</h2></div><div id="home-workflows" class="home-workflows"></div><button id="home-custom-task" class="text-button home-custom-task">Write your own task →</button></section>
        <section class="home-recent" aria-labelledby="home-recent-heading"><div class="home-section-heading"><h2 id="home-recent-heading">Pick up where you left off</h2><button id="home-all-runs" class="text-button">All runs →</button></div><div id="home-recent-runs"></div></section></div>
        <section class="home-setup" aria-labelledby="home-setup-heading"><div class="home-section-heading"><h2 id="home-setup-heading">Your setup</h2><button id="home-check-setup" class="text-button">Check runtime</button></div><div class="home-setup-items"><button id="home-model" class="home-setup-item"><span class="home-setup-dot" aria-hidden="true"></span><span><strong>Model</strong><span id="home-model-status"></span></span><span aria-hidden="true">›</span></button><button id="home-runtime" class="home-setup-item"><span class="home-setup-dot" aria-hidden="true"></span><span><strong>Runtime</strong><span id="home-runtime-status"></span></span><span aria-hidden="true">›</span></button></div><p id="home-trust" class="muted" hidden>Trust this workspace to run workflows or open configured proof files.</p></section>
        <footer class="home-footer">Your machine · Your model · Changes reviewed by you</footer>
      </div></div></section>
      <section id="runs-view" class="view" hidden>
        <header class="history-heading"><div><h2>Run history</h2><p class="muted">Find a task, pick up a result, or clear old runs.</p></div><button id="history-switch" class="text-button" title="Search runs with VS Code Quick Pick">Quick switch…</button></header>
        <div class="history-toolbar"><label class="search-box history-search"><span id="history-search-icon"></span><input id="history-search" type="search" maxlength="200" placeholder="Search tasks, files, projects…" aria-label="Search all saved runs"></label><div class="history-filters"><select id="history-project" aria-label="Filter runs by project"><option value="">All projects</option></select><select id="history-status" aria-label="Filter runs by status"><option value="all">All runs</option><option value="active">Running</option><option value="pinned">Pinned</option><option value="completed">Completed</option><option value="unfinished">Unfinished</option><option value="failed">Failed</option><option value="stopped">Stopped</option><option value="controller unavailable">Controller unavailable</option><option value="imported">Imported</option></select><select id="history-sort" aria-label="Sort runs"><option value="newest">Newest first</option><option value="oldest">Oldest first</option></select></div></div>
        <div class="history-selection"><label><input id="history-select-page" type="checkbox"> Select page</label><span id="history-selection-count" class="muted"></span><button id="history-clear-selection" class="text-button" hidden>Clear</button><button id="history-delete-selected" class="button secondary" disabled>Delete selected</button></div>
        <div id="history-scroll" class="scroll history-scroll"><div id="history-list" role="list" aria-label="Saved runs"></div><div id="history-empty" class="empty-state" hidden><strong id="history-empty-title">No runs yet</strong><p id="history-empty-description">Start a task to see its progress and result here.</p></div></div>
        <footer class="history-paging"><span id="history-page-label" class="muted" role="status"></span><button id="history-previous" class="text-button" aria-label="Previous page of runs">← Previous</button><button id="history-next" class="text-button" aria-label="Next page of runs">Next →</button></footer>
      </section>
      <section id="task-view" class="view"><div id="task-scroll" class="scroll task-scroll"><div id="conversation" class="conversation"></div></div></section>
      <section id="trace-view" class="view" hidden>
        <div class="trace-toolbar"><label class="search-box"><span id="search-icon"></span><input id="search" type="search" placeholder="Search loaded turns…" maxlength="200" aria-label="Search loaded turns"></label><select id="trace-kind" aria-label="Activity type"><option value="all">All activity</option><option value="edits">Edits</option><option value="lean">Lean checks</option><option value="errors">Diagnostics & errors</option></select><select id="agent-filter" aria-label="Filter by agent"><option value="all">All agents</option></select><button id="collapse-all" class="text-button">Collapse all</button></div>
        <div class="trace-overview"><div id="trace-metrics" class="trace-metrics"></div><button id="follow-live" class="text-button">Follow live</button></div>
        <div id="activity-map" class="activity-map" aria-label="Model turn activity"></div>
        <div class="trace-workspace"><div id="trace-scroll" class="scroll trace-scroll"><div id="trace-list" class="trace-list" role="list" aria-label="Model turns"></div><div id="trace-empty" class="empty-state" hidden>No matching activity in this page.</div></div><aside id="inspector" class="inspector" hidden><header class="inspector-heading"><span id="inspector-title"></span><button id="close-inspector" class="icon-button" aria-label="Close details">×</button></header><div id="inspector-actions" class="inspector-actions"></div><div id="inspector-body" class="scroll inspector-body"></div></aside></div>
        <footer class="trace-paging"><div class="inline-actions"><button id="previous-page" class="text-button">← Earlier page</button><button id="more-turns" class="text-button">Show more turns</button><button id="return-live" class="text-button">Latest</button></div><span id="trace-page-label" class="muted"></span><details class="menu"><summary aria-label="Trace exports">···</summary><div class="menu-items"><button id="raw-trace">Open raw JSONL</button><button id="run-log">Open run log</button><button id="show-problems">Show findings in Problems</button></div></details></footer>
      </section>
      <section id="changes-view" class="view" hidden><div id="review-empty" class="empty-state"><strong>Review a result before accepting it.</strong><p>Changes appear here when a task has saved a candidate.</p><button id="load-review" class="button primary">Review changes</button></div><div id="review-content" class="review-content" hidden><header class="review-heading"><div><h2 id="review-title">Review changes</h2><p id="review-description" class="muted"></p></div><span id="review-verdict" class="badge"></span></header><div class="review-grid"><nav id="review-files" class="review-files" aria-label="Changed files"></nav><div class="review-main"><div class="diff-toolbar"><strong id="diff-filename"></strong><span id="diff-stats"></span><button id="full-comparison" class="text-button">Full comparison ↗</button></div><div id="diff-scroll" class="scroll diff-scroll"><table class="diff-table" aria-label="Read-only source changes"><tbody id="diff-lines"></tbody></table></div><div id="diff-note" class="review-note" hidden></div></div></div><div id="review-error" class="review-error" role="alert" hidden></div><footer class="review-footer"><div id="review-next" class="review-next"></div><div class="review-buttons"><button id="discard-review" class="text-button">Close review</button><button id="undo-review" class="button secondary" hidden>Undo accepted changes</button><button id="open-reviewed-file" class="button secondary" hidden>Open file</button><button id="accept-all" class="button secondary" hidden>Accept all & save</button><button id="accept-file" class="button primary">Accept & save</button></div><p class="trust-note">Review is plain text. Accepting adds executable Lean source to your trusted project.</p></footer></div></section>
    </div>
    <form id="composer" class="composer"><div id="followup-row" class="followup-row" hidden><label><input id="continue-candidate" type="checkbox"> Continue from this result</label><span class="muted">New attempt</span></div><div class="composer-context"><select id="workflow" aria-label="Lean workflow"></select><select id="scope" aria-label="Task scope"><option value="file">Current file</option><option value="selection">Selection</option><option value="files">Choose files…</option><option value="project">Project</option></select><span id="file-context" class="file-context"></span></div><textarea id="prompt" rows="3" maxlength="32000" placeholder="Ask Eureka to prove, formalize, or explain…" aria-label="Task instructions"></textarea><div class="composer-footer"><button id="model-config" type="button" class="model-button"></button><span id="composer-hint" class="muted"></span><button id="send-task" type="submit" class="send-button" aria-label="Send task" title="Send task · Enter"></button></div></form>
    <div id="announcement" class="visually-hidden" role="status" aria-live="polite"></div>
  </div>`;
  $('new-task').append(icon('plus')); $('stop-task').append(icon('stop')); $('expand-editor').append(icon('external')); $('send-task').append(icon('arrow')); $('search-icon').append(icon('search'));
  $('home-brand').onclick = () => chooseTab('home');
  $('new-task').onclick = () => send('command', { command: 'newTask' });
  $('browse-runs').onclick = () => { chooseTab('runs'); $('history-search').focus(); };
  $('history-switch').onclick = () => send('command', { command: 'switchRun' });
  document.querySelectorAll('[data-command]').forEach(b => b.onclick = () => { send('command', { command: b.dataset.command }); b.closest('details').open = false; });
  document.querySelectorAll('[data-tab]').forEach(b => b.onclick = () => { chooseTab(b.dataset.tab); if (b.dataset.tab === 'changes' && !state?.review && state?.run?.reviewable && !state.run.owned) send('review'); });
  document.querySelector('.tabs').onkeydown = e => {
    if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(e.key) || !e.target.dataset.tab) return;
    e.preventDefault(); const tabs = [...document.querySelectorAll('[data-tab]')], index = tabs.indexOf(e.target);
    const next = e.key === 'Home' ? 0 : e.key === 'End' ? tabs.length - 1 : (index + (e.key === 'ArrowRight' ? 1 : -1) + tabs.length) % tabs.length;
    tabs[next].focus(); tabs[next].click();
  };
  $('stop-task').onclick = () => send('stop');
  $('expand-editor').onclick = () => send(ui.tab === 'changes' ? 'review' : 'openEditor', { tab: ui.tab });
  $('error-open-proof').onclick = () => { $('error-banner').hidden = true; send('command', { command: 'openProofFile' }); };
  $('dismiss-error').onclick = () => { $('error-banner').hidden = true; };
  $('model-config').onclick = () => send('command', { command: 'configureModel' });
  $('workflow').onchange = persist; $('scope').onchange = () => { updateComposer(); persist(); };
  $('prompt').value = remembered.draft || '';
  $('prompt').oninput = () => { updateComposer(); persist(); };
  $('prompt').onkeydown = e => { if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); if (!$('send-task').disabled) $('composer').requestSubmit(); } };
  $('continue-candidate').onchange = e => { ui.continueFrom = e.target.checked; updateComposer(); };
  $('composer').onsubmit = e => {
    e.preventDefault();
    if (state?.run?.owned) { send('stop'); return; }
    if (!state?.context?.runtimeReady) { send('command', { command: 'setup' }); return; }
    if (!state?.context?.connected) { send('command', { command: 'configureModel' }); return; }
    if (!$('prompt').value.trim() || ui.pending) return;
    ui.pending = true; updateComposer();
    send('startTask', { workflow: $('workflow').value, scope: $('scope').value, prompt: $('prompt').value.trim(), ...(ui.continueFrom && state?.selected ? { continueFrom: state.selected } : {}) });
  };
  $('search').oninput = e => { ui.query = e.target.value.toLowerCase(); traceSignature = ''; renderTrace(); };
  $('trace-kind').onchange = e => { ui.kind = e.target.value; traceSignature = ''; renderTrace(); };
  $('agent-filter').onchange = e => send('filter', { agent: e.target.value });
  $('collapse-all').onclick = () => { ui.expanded.clear(); traceSignature = ''; renderTrace(); };
  $('follow-live').onclick = () => { ui.follow = true; $('trace-scroll').scrollTop = $('trace-scroll').scrollHeight; text('follow-live', 'Following live'); };
  $('trace-scroll').onscroll = () => { const v = $('trace-scroll'); if (v.scrollHeight - v.scrollTop - v.clientHeight > 80) { ui.follow = false; text('follow-live', 'Jump to latest'); } };
  $('previous-page').onclick = () => { ui.follow = false; send('previous'); };
  $('more-turns').onclick = () => send('earlier'); $('return-live').onclick = () => { ui.follow = true; send('live'); };
  $('raw-trace').onclick = () => send('raw'); $('run-log').onclick = () => send('log'); $('show-problems').onclick = () => send('problems');
  $('close-inspector').onclick = () => { ui.detail = null; $('inspector').hidden = true; };
  $('load-review').onclick = () => send('review');
  const reviewAction = (type, fields = {}) => state?.review && send(type, { reviewId: state.review.id, ...fields });
  $('accept-file').onclick = () => reviewAction('accept', { file: state.review.selectedFile });
  $('accept-all').onclick = () => reviewAction('accept', { all: true });
  $('undo-review').onclick = () => reviewAction('undoReview');
  $('discard-review').onclick = () => reviewAction('discardReview');
  $('open-reviewed-file').onclick = () => reviewAction('openReviewedFile');
  $('full-comparison').onclick = () => reviewAction('openComparison');
  const refreshReview = button('Refresh comparison', () => send('refreshReview'), 'text-button');
  refreshReview.id = 'refresh-review'; $('discard-review').after(refreshReview);
  const discardChanges = button('Discard changes', () => reviewAction('discardChanges'), 'button secondary');
  discardChanges.id = 'discard-changes'; refreshReview.after(discardChanges);
  function updateComposer() {
    const context = state?.context || {}, owned = !!state?.run?.owned;
    $('continue-candidate').checked = ui.continueFrom;
    $('scope').disabled = ui.continueFrom;
    text('file-context', ui.continueFrom ? (state?.run?.files || []).join(', ') : context.file ? `${context.file}${$('scope').value === 'selection' && context.selection ? `:${context.selection}` : ''}` : 'No Lean file selected');
    text('model-config', `${context.connected ? '●' : '○'} ${context.model || 'Connect model'} ⌄`);
    $('model-config').classList.toggle('connected', !!context.connected);
    text('composer-hint', ui.pending ? 'Preparing task…' : owned ? 'Your draft is kept while this runs' : !context.runtimeReady ? 'Set up the runtime first' : !context.connected ? 'Connect a model to begin' : 'Enter to send');
    $('send-task').replaceChildren(icon(owned ? 'stop' : 'arrow'));
    $('send-task').setAttribute('aria-label', owned ? 'Stop and save progress' : 'Send task');
    $('send-task').disabled = ui.pending || (!owned && context.runtimeReady && context.connected && (!$('prompt').value.trim() || (!ui.continueFrom && ['file', 'selection'].includes($('scope').value) && !context.file)));
    $('followup-row').hidden = !state?.run || !!state.run.noteSources || owned || !(state.agents || []).some(a => a.hasCandidate);
    $('composer').classList.toggle('pending', ui.pending);
  }
  $('home-choose-file').onclick = () => send('command', { command: 'openProofFile' });
  $('home-custom-task').onclick = () => send('command', { command: 'newTask' });
  $('home-active').onclick = () => { chooseTab('runs'); $('history-status').value = 'active'; queryHistory(); };
  $('home-all-runs').onclick = () => chooseTab('runs');
  $('home-model').onclick = () => send('command', { command: 'configureModel' });
  $('home-runtime').onclick = () => send('command', { command: 'setup' });
  $('home-check-setup').onclick = () => send('command', { command: 'checkSetup' });
  const homeWorkflows = [
    ['Prove', 'Fill the proof holes', 'autoprove', 'check'],
    ['Formalize', 'Turn a claim into Lean', 'formalize', 'sparkle'],
    ['Draft', 'Shape a new argument', 'draft', 'rename'],
    ['Refactor', 'Improve an existing proof', 'refactor', 'code'],
    ['Explain', 'Understand the mathematics', 'learn', 'book'],
    ['Notes to Lean', 'Markdown, text & LaTeX', 'notes', 'book'],
  ];
  for (const [title, description, workflow, glyph] of homeWorkflows) {
    const tile = button('', () => workflow === 'notes' ? send('command', { command: 'autoformalizeNotes' }) : send('composeWorkflow', { workflow }), 'home-workflow');
    tile.dataset.workflow = workflow; tile.append(icon(glyph), el('strong', title), el('span', description)); $('home-workflows').append(tile);
  }
  function renderHome() {
    const h = state.home || {}, c = state.context || {}, p = h.project;
    const sig = JSON.stringify([h, c]); if (homeSignature === sig) return; homeSignature = sig;
    const focus = document.activeElement?.dataset.homeFocus;
    $('home-active').hidden = !h.activeCount; text('home-active', `${h.activeCount || 0} running`);
    text('home-project-name', p?.name || 'Open a Lean project');
    text('home-project-file', p?.file || c.file || 'Choose a configured proof file to get started.');
    text('home-toolchain', p?.toolchain || ''); $('home-toolchain').hidden = !p?.toolchain;
    text('home-project-hint', p ? p.configured ? 'This file is a configured proof target. Use CodeLens in the editor, or start below.' : p.files?.length ? 'This file is outside the proof scope. Open one of the configured files below, or choose another project.' : 'Configure this project’s proof targets before running a workflow.' : 'Use the file picker to find prepared projects in this workspace.');
    $('home-project-hint').classList.toggle('warning', !!p && !p.configured);
    const files = $('home-proof-files'); files.replaceChildren();
    if (p && !p.configured) {
      for (const file of (p.files || []).slice(0, 3)) { const b = button(`Open ${file} ↗`, () => send('openProofFile', { root: p.root, file }), 'text-button'); b.dataset.homeFocus = file; b.disabled = !c.trusted; files.append(b); }
      if (!p.files?.length) files.append(button('Configure proof targets…', () => send('command', { command: 'prepareProject' }), 'text-button'));
    }
    text('home-project-count', h.projects?.length ? `${h.projects.length} configured ${h.projects.length === 1 ? 'project' : 'projects'} available in the file picker` : '');
    text('home-model-status', c.connected ? c.model : 'Connect a model'); $('home-model').classList.toggle('configured', !!c.connected);
    text('home-runtime-status', c.runtimeReady ? 'Configured · checked before each run' : 'Set up the local runtime'); $('home-runtime').classList.toggle('configured', !!c.runtimeReady);
    $('home-trust').hidden = c.trusted !== false;
    for (const id of ['home-choose-file', 'home-check-setup', 'home-runtime']) $(id).disabled = c.trusted === false;
    document.querySelectorAll('.home-workflow').forEach(b => { b.disabled = c.trusted === false; });
    const recent = $('home-recent-runs'); recent.replaceChildren();
    for (const r of h.recent || []) {
      const row = button('', () => send('select', { id: r.id }), 'home-recent-run'); row.dataset.homeFocus = r.id;
      const copy = el('span', null, 'home-recent-copy'); copy.append(el('strong', r.title), el('span', `${r.project} · ${new Date(r.started).toLocaleDateString([], { month: 'short', day: 'numeric' })}`));
      row.append(el('span', r.active ? '●' : '○', r.active ? 'home-run-dot running' : 'home-run-dot'), copy, el('span', r.active ? 'Running' : r.status, 'home-run-status')); recent.append(row);
    }
    if (!h.recent?.length) { const empty = el('div', null, 'home-empty'); empty.append(el('strong', 'Your next idea starts here.'), el('p', 'Tasks, progress, and results will appear here as you work.')); recent.append(empty); }
    if (focus) [...document.querySelectorAll('[data-home-focus]')].find(n => n.dataset.homeFocus === focus)?.focus({ preventScroll: true });
  }
  function queryHistory(reset = true) {
    clearTimeout(historyTimer);
    if (reset) { historyFilter.page = 0; checkedRuns.clear(); }
    historyFilter.query = $('history-search').value;
    historyFilter.project = $('history-project').value;
    historyFilter.status = $('history-status').value;
    historyFilter.sort = $('history-sort').value;
    send('historyQuery', { ...historyFilter });
  }
  $('history-search-icon').append(icon('search'));
  $('history-search').oninput = () => { clearTimeout(historyTimer); historyTimer = setTimeout(() => queryHistory(), 150); };
  for (const id of ['history-project', 'history-status', 'history-sort']) $(id).onchange = () => queryHistory();
  $('history-previous').onclick = () => { historyFilter.page = Math.max(0, historyFilter.page - 1); queryHistory(false); };
  $('history-next').onclick = () => { historyFilter.page++; queryHistory(false); };
  $('history-select-page').onchange = e => { for (const r of state?.history?.items || []) if (!r.active) { if (e.target.checked && checkedRuns.size < 1000) checkedRuns.add(r.id); else if (!e.target.checked) checkedRuns.delete(r.id); } historySignature = ''; renderHistory(); };
  $('history-clear-selection').onclick = () => { checkedRuns.clear(); historySignature = ''; renderHistory(); };
  $('history-delete-selected').onclick = () => send('deleteRuns', { ids: [...checkedRuns] });
  function renderHistory() {
    const h = state.history; text('history-count', h?.total || '');
    if (!h) return;
    // Ignore an older refresh captured while a newer search was in flight.
    if (['query', 'status', 'project', 'sort'].some(k => h.filter[k] !== historyFilter[k])) return;
    historyFilter.page = h.filter.page;
    const projects = JSON.stringify(h.projects);
    if (projectSignature !== projects) {
      projectSignature = projects; const picker = $('history-project'); picker.replaceChildren();
      const all = el('option', 'All projects'); all.value = ''; picker.append(all);
      for (const project of h.projects) { const o = el('option', project.label); o.value = project.root; o.title = project.root; picker.append(o); }
      picker.value = historyFilter.project;
    }
    for (const r of h.items) if (r.active) checkedRuns.delete(r.id);
    const sig = JSON.stringify([h, state.selected, [...checkedRuns]]); if (sig === historySignature) return; historySignature = sig;
    const focus = document.activeElement?.dataset.historyFocus, scroll = $('history-scroll').scrollTop;
    const list = $('history-list'); list.replaceChildren();
    const now = new Date(), yesterday = new Date(); yesterday.setDate(now.getDate() - 1);
    let group = '';
    for (const r of h.items) {
      const date = new Date(r.started), nextGroup = r.pinned ? 'Pinned' : date.toDateString() === now.toDateString() ? 'Today' : date.toDateString() === yesterday.toDateString() ? 'Yesterday' : 'Earlier';
      if (group !== nextGroup) { group = nextGroup; list.append(el('h3', group, 'history-group')); }
      const row = el('div', null, 'history-row'); row.dataset.runId = r.id; row.setAttribute('role', 'listitem'); row.classList.toggle('current', r.id === state.selected); row.classList.toggle('checked', checkedRuns.has(r.id));
      const check = el('input'); check.type = 'checkbox'; check.checked = checkedRuns.has(r.id); check.disabled = r.active || h.busy || (checkedRuns.size >= 1000 && !check.checked); check.setAttribute('aria-label', `Select ${r.title}`); check.dataset.historyFocus = r.id + ':select'; check.title = r.active ? 'Stop this run before deleting it' : 'Select run';
      check.onchange = () => { check.checked ? checkedRuns.add(r.id) : checkedRuns.delete(r.id); historySignature = ''; renderHistory(); };
      const open = button('', () => { chooseTab('task'); send('select', { id: r.id }); }, 'history-open'); open.dataset.historyFocus = r.id + ':open'; open.title = [r.title, r.root, ...(r.files || [])].filter(Boolean).join(' · ');
      if (r.id === state.selected) open.setAttribute('aria-current', 'true');
      open.append(el('span', r.title, 'history-title'));
      const meta = el('span', null, 'history-meta'); meta.append(el('span', r.project, 'history-project'), el('span', `${r.workflow} · ${date.toLocaleDateString([], { month: 'short', day: 'numeric' })}, ${time(r.started)}`)); open.append(meta);
      const status = el('span', r.active ? 'Running' : r.status, `history-status ${r.active ? 'running' : r.status === 'failed' ? 'warning' : ''}`); open.append(status);
      const actions = el('div', null, 'history-actions');
      const pin = button(r.pinned ? '★' : '☆', () => send('pinRun', { id: r.id }), 'icon-button'); pin.title = r.pinned ? 'Unpin run' : 'Pin run'; pin.setAttribute('aria-label', `${pin.title}: ${r.title}`); pin.setAttribute('aria-pressed', String(r.pinned)); pin.dataset.historyFocus = r.id + ':pin';
      const rename = iconButton(`Rename ${r.title}`, 'rename', () => send('renameRun', { id: r.id })); rename.dataset.historyFocus = r.id + ':rename';
      const remove = iconButton(`${r.imported ? 'Remove from history' : 'Delete run'}: ${r.title}`, 'trash', () => send('deleteRuns', { ids: [r.id] })); remove.disabled = r.active || h.busy; remove.dataset.historyFocus = r.id + ':delete';
      actions.append(pin, rename, remove); row.append(check, open, actions); list.append(row);
    }
    const eligible = h.items.filter(r => !r.active), selected = eligible.filter(r => checkedRuns.has(r.id));
    $('history-select-page').checked = !!eligible.length && selected.length === eligible.length; $('history-select-page').indeterminate = !!selected.length && selected.length < eligible.length; $('history-select-page').disabled = !eligible.length || h.busy;
    text('history-selection-count', checkedRuns.size ? `${checkedRuns.size} selected` : `${h.matched} runs`);
    $('history-clear-selection').hidden = !checkedRuns.size; $('history-delete-selected').disabled = !checkedRuns.size || h.busy;
    text('history-delete-selected', h.busy ? 'Deleting…' : checkedRuns.size ? `Delete (${checkedRuns.size})` : 'Delete selected');
    $('history-empty').hidden = !!h.items.length;
    text('history-empty-title', h.total ? 'No matching runs' : 'No runs yet'); text('history-empty-description', h.total ? 'Try a different search or filter.' : 'Start a task to see its progress and result here.');
    text('history-page-label', h.matched ? `${h.filter.page * 50 + 1}–${h.filter.page * 50 + h.items.length} of ${h.matched}` : '0 runs');
    $('history-previous').disabled = h.filter.page === 0; $('history-next').disabled = h.filter.page + 1 >= h.pages;
    $('history-scroll').scrollTop = scroll;
    if (focus) [...list.querySelectorAll('[data-history-focus]')].find(n => n.dataset.historyFocus === focus)?.focus({ preventScroll: true });
  }
  function callError(call) { const d = (call.end || call.start)?.data || {}, s = d.summary; return !!d.error || Number(s?.errors) > 0 || (s?.total > 0 && s.succeeded < s.total) || Number(s?.exit) > 0; }
  function callLabel(call) {
    const d = (call.end || call.start)?.data || {}, s = d.summary || {}; let a = {};
    try { a = JSON.parse(call.start?.data?.arguments || d.arguments || '{}'); } catch {}
    const file = a.path || s.path || '';
    const names = { read_file: 'Read file', read_guide: 'Read guide', write_file: 'Write file', apply_patch: 'Edit source', lean_sync: 'Check Lean', lean_check: 'Try Lean commands', lean_goals: 'Inspect goals', lean_todo: 'Inspect proof holes', shell: 'Run command', spawn_subagents: 'Delegate a lemma', submit: 'Submit proof', finish_report: 'Finish report' };
    let description = file;
    if (call.name === 'lean_check' && s.total != null) description = `${s.succeeded}/${s.total} succeeded`;
    else if (call.name === 'lean_sync' && s.errors != null) description = `${file}${file ? ' · ' : ''}${s.errors ? `${s.errors} diagnostics` : 'no errors'}`;
    else if (call.name === 'apply_patch') description = `${(s.paths || []).join(', ')}${s.added == null ? '' : ` · +${s.added} −${s.removed}`}`;
    else if (call.name === 'shell') description = s.command || a.command || '';
    return { name: names[call.name] || call.name || 'Tool', description: String(description).replace(/\s+/g, ' ').slice(0, 180) };
  }
  function inspect(seq, kind, title, turnKey) {
    if (ui.tab !== 'trace') chooseTab('trace');
    ui.detail = { seq, kind, title, turnKey }; ui.selectedTurn = turnKey || ui.selectedTurn;
    $('inspector').hidden = false; text('inspector-title', title); $('inspector-body').replaceChildren(el('p', 'Loading details…', 'muted'));
    $('inspector-actions').replaceChildren();
    if (kind !== 'tool') for (const [label, value] of [['Answer', 'answer'], ['Reasoning', 'reasoning'], ['Request', 'request'], ['Raw', 'raw']]) $('inspector-actions').append(button(label, () => inspect(seq, value, label, turnKey), `detail-tab ${kind === value ? 'active' : ''}`));
    else $('inspector-actions').append(button('Full record ↗', () => send('record', { seq }), 'text-button'));
    if (kind === 'tool') {
      const call = (state.turns || []).flatMap(t => t.calls).find(c => (c.end || c.start)?.seq === seq);
      const data = (call?.end || call?.start)?.data || {}; let args = {};
      try { args = JSON.parse(data.arguments || '{}'); } catch {}
      const file = String(data.summary?.path || args.path || '').replace(/^\/work\//, '');
      if (state.run.files?.includes(file)) $('inspector-actions').append(button('Open source ↗', () => send('source', { file, line: data.summary?.diagnostics?.[0]?.line || 0 }), 'text-button'));
      if (data.summary?.diagnostics?.length) $('inspector-actions').append(button('Show in Problems', () => send('problems'), 'text-button'));
    }
    const requestId = ++detailRequest; send('detail', { seq, kind, requestId });
    document.querySelectorAll('.turn-row').forEach(n => n.classList.toggle('selected', n.dataset.key === ui.selectedTurn));
  }
  function renderTask() {
    if (ui.tab !== 'task') return;
    const sig = JSON.stringify([state.selected, state.run?.status, state.run?.dismissed, state.events, state.agents?.map(a => [a.phase, a.note, a.stream]), state.context?.connected, state.context?.runtimeReady, state.review?.files]);
    if (sig === taskSignature) return; taskSignature = sig;
    const scroll = $('task-scroll'), old = scroll.scrollTop, nearBottom = scroll.scrollHeight - old - scroll.clientHeight < 80, content = $('conversation'); content.replaceChildren();
    if (!state.run) {
      const welcome = el('div', null, 'welcome'); welcome.append(el('span', 'ε', 'welcome-mark'), el('h2', 'Work through the mathematics.'), el('p', 'Prove a claim, formalize an idea, or understand a Lean proof.', 'muted'));
      const suggestions = el('div', null, 'suggestions');
      for (const [title, description, workflow, prompt] of [['Prove', 'Complete the proof holes', 'autoprove', 'Complete the proof holes in this file without changing the theorem statements.'], ['Explain', 'Understand a proof', 'learn', 'Explain this Lean file and its main proof ideas.'], ['Formalize', 'Turn a claim into Lean', 'formalize', 'Formalize the following mathematical claim: ']]) {
        const b = button('', () => ask(workflow, prompt), 'suggestion'); b.append(el('strong', title), el('span', description, 'muted'), el('span', '↗', 'suggestion-arrow')); suggestions.append(b);
      }
      suggestions.append(button('Autoformalize a collection of notes…', () => send('command', { command: 'autoformalizeNotes' }), 'button secondary'));
      welcome.append(suggestions); content.append(welcome); return;
    }
    const prompt = state.run.prompt || `Run ${state.run.workflow} on ${(state.run.files || []).join(', ') || 'the saved trajectory'}.`;
    const user = el('div', null, 'user-message');
    if (state.run.parentRun) user.append(button('↶ Previous task', () => send('select', { id: state.run.parentRun }), 'text-button'));
    user.append(el('span', 'You', 'message-author'), el('div', prompt, 'user-text')); content.append(user);
    const assistant = el('div', null, 'assistant-message'); assistant.append(el('div', 'ε  Eureka', 'message-author'));
    if (state.run.noteSources) assistant.append(el('p', `${state.run.noteSources.length} source notes · ${state.run.files.length} proposed modules. Inspect the coverage report for skipped claims and unresolved proofs.`, 'muted'));
    const agents = state.agents || [], verified = agents.some(a => a.status === 'verified'), hasCandidate = agents.some(a => a.hasCandidate);
    const lead = agents.find(a => !a.parent && a.role?.toLowerCase() !== 'subagent') || agents[0];
    if (state.run.owned) {
      assistant.append(el('div', lead?.phase || 'Preparing the Lean workspace…', 'live-phase'));
      const recent = (state.turns || []).flatMap(t => t.calls.map(c => ({ call: c, turn: t }))).slice(-5), activity = el('div', null, 'recent-activity');
      for (const { call, turn } of recent) activity.append(toolRow(call, turn));
      assistant.append(activity, button(`View trace · ${state.tools || 0} tool calls →`, () => { chooseTab('trace'); if (sidebar) send('openEditor', { tab: 'trace' }); }, 'text-button'));
      const stream = agents.find(a => a.stream?.text)?.stream;
      if (stream) assistant.append(disclosure('Live output', stream.text, 'live-stream', 'live-output'));
    } else {
      const title = state.run.imported ? 'Saved trajectory' : verified ? 'Proof verification passed.' : lead?.status === 'reported' ? 'The report is ready.' : state.run.status === 'stopped' ? 'Stopped. Progress was saved.' : state.run.status === 'failed' ? 'This task needs attention.' : 'The task has finished.';
      assistant.append(el('h2', title, verified && !state.run.imported ? 'success-heading' : 'result-heading'));
      if (lead?.note) assistant.append(disclosure('Read the result', lead.note, 'result-note', 'report-note'));
      const accepted = state.review?.files?.filter(f => f.status === 'accepted').length || 0;
      if (state.run.reviewable && hasCandidate) {
        const result = el('div', null, 'result-card'); result.append(el('strong', state.run.dismissed ? 'Candidate discarded. Your files were kept.' : `${(state.run.files || []).length} file${state.run.files?.length === 1 ? '' : 's'} ${accepted ? 'accepted' : 'ready to review'}`), el('span', (state.run.files || []).join(', '), 'muted'));
        result.append(button(state.run.dismissed ? 'Review again' : accepted ? 'View accepted changes' : 'Review changes', () => { chooseTab('changes'); send('review'); }, state.run.dismissed ? 'button secondary' : 'button primary')); assistant.append(result);
      }
      if (state.run.status === 'failed') assistant.append(button('Open run log', () => send('log'), 'button secondary'));
    }
    const usage = state.usage || {}, totals = el('div', `${compact(usage.input_tokens)} input · ${compact(usage.output_tokens)} output · ${state.tools || 0} tools`, 'message-meta'); assistant.append(totals);
    content.append(assistant);
    scroll.scrollTop = nearBottom ? scroll.scrollHeight : old;
  }
  function toolRow(call, turn) {
    const e = call.end || call.start, label = callLabel(call), b = button('', () => inspect(e.seq, 'tool', label.name, turn.key), 'tool-row');
    b.append(el('span', call.end ? callError(call) ? '!' : '✓' : '◌', `activity-dot ${callError(call) ? 'warning' : call.end ? 'success' : 'running'}`), el('span', label.name, 'tool-name'), el('span', label.description, 'tool-description'), el('span', '↗', 'row-arrow'));
    b.title = `${label.name}${label.description ? ` · ${label.description}` : ''}`; return b;
  }
  function filteredTurns() {
    return (state.turns || []).filter(t => {
      const names = t.calls.map(c => c.name), errors = t.calls.some(callError) || t.marks.some(m => ['agent_error', 'request_retry'].includes(m.event));
      if (ui.kind === 'errors' && !errors) return false;
      if (ui.kind === 'edits' && !names.some(n => ['write_file', 'apply_patch'].includes(n))) return false;
      if (ui.kind === 'lean' && !names.some(n => n.startsWith('lean_'))) return false;
      const search = `${t.n} #${t.n} ${t.attempt} ${t.model?.data?.text || ''} ${t.calls.map(c => `${c.name} ${(c.end || c.start)?.data?.arguments || ''}`).join(' ')}`.slice(0, 24000).toLowerCase();
      return !ui.query || search.includes(ui.query);
    });
  }
  function renderTrace() {
    if (!state?.run || ui.tab !== 'trace') return;
    const sig = JSON.stringify([state.selected, state.events, state.filter, state.historical, state.turns[0]?.key, state.turns.length, ui.query, ui.kind, [...ui.expanded]]);
    if (sig === traceSignature) return; traceSignature = sig;
    const scroll = $('trace-scroll'), oldScroll = scroll.scrollTop, list = $('trace-list'); list.replaceChildren();
    const turns = filteredTurns(); $('trace-empty').hidden = !!turns.length;
    for (const turn of turns) {
      const row = el('div', null, `turn-row ${turn.key === ui.selectedTurn ? 'selected' : ''}`); row.dataset.key = turn.key; row.setAttribute('role', 'listitem');
      const expanded = ui.expanded.has(turn.key), errors = turn.calls.filter(callError).length, summary = button('', () => {
        ui.expanded.has(turn.key) ? ui.expanded.delete(turn.key) : ui.expanded.add(turn.key); ui.follow = false; traceSignature = ''; renderTrace();
      }, 'turn-summary');
      summary.setAttribute('aria-expanded', String(expanded)); summary.append(icon(expanded ? 'expand' : 'right'), el('span', turn.n ? `Turn ${turn.n}` : 'Setup', 'turn-number'), el('span', turn.attempt.replace('attempt-', '#').replace(/#0+/, '#'), 'agent-name'));
      const titles = turn.calls.slice(0, 3).map(c => callLabel(c).name), label = titles.join(' · ') || turn.marks.at(-1)?.event?.replaceAll('_', ' ') || 'Waiting for model';
      summary.append(el('span', label, 'turn-description'), ...(errors ? [badge(`${errors} diagnostic${errors === 1 ? '' : 's'}`, 'warning')] : []), el('span', compact(turn.model?.data?.usage?.output_tokens), 'turn-tokens'), el('span', time(turn.ts), 'turn-time')); row.append(summary);
      if (expanded) {
        const children = el('div', null, 'turn-children');
        if (turn.model) {
          const answer = turn.model.data.text;
          if (answer) children.append(el('div', answer, 'answer-preview'));
          const actions = el('div', null, 'inline-actions');
          for (const [label, kind] of [['Answer', 'answer'], ['Reasoning', 'reasoning'], ['Request', 'request']]) actions.append(button(label, () => inspect(turn.model.seq, kind, `${label} · turn ${turn.n}`, turn.key), 'text-button'));
          children.append(actions);
        }
        for (const call of turn.calls) children.append(toolRow(call, turn));
        for (const mark of turn.marks) children.append(button(mark.event.replaceAll('_', ' '), () => inspect(mark.seq, 'raw', mark.event.replaceAll('_', ' '), turn.key), 'event-row'));
        if (turn.spawned.length) children.append(el('div', `↳ ${turn.spawned.join(', ')}`, 'muted compact-note'));
        if (turn.waits) children.append(el('div', `${turn.waits} subagent waits · ${number(turn.waitMs)} ms`, 'muted compact-note'));
        row.append(children);
      }
      list.append(row);
    }
    scroll.scrollTop = ui.follow && !state.historical ? scroll.scrollHeight : oldScroll;
    text('follow-live', state.historical ? 'Historical page' : ui.follow ? 'Following live' : 'Jump to latest');
    const u = state.usage || {};
    $('trace-metrics').replaceChildren(el('span', `${compact(u.input_tokens)} input`, 'muted'), el('span', `${compact(u.output_tokens)} output`, 'muted'), el('span', `${number(state.tools)} tools`, 'muted'), disclosure('Token detail', `${number(u.input_tokens)} input, including ${number(u.cached_input_tokens)} cached\n${number(u.output_tokens)} output, including ${number(u.reasoning_tokens)} reasoning`, 'usage', 'usage-detail'));
    const agent = $('agent-filter'); agent.replaceChildren();
    for (const [value, label] of [['all', 'All agents'], ...(state.agents || []).map(a => [a.id, `${a.parent ? '↳ ' : ''}${a.label}`])]) { const o = el('option', label); o.value = value; agent.append(o); }
    agent.value = state.filter || 'all';
    $('previous-page').hidden = !state.hasEarlier; $('more-turns').hidden = state.totalTurns <= state.turns.length; $('return-live').hidden = !state.historical;
    text('trace-page-label', `${turns.length} shown · ${state.historical ? 'earlier history' : 'recent activity'}`);
    renderActivityMap(turns);
  }
  function renderActivityMap(turns) {
    const target = $('activity-map'); target.replaceChildren();
    const values = turns.filter(t => t.model).slice(-100), max = Math.max(1, ...values.map(t => t.model.data.usage?.output_tokens || 0));
    if (!values.length) return;
    const ns = 'http://www.w3.org/2000/svg', svg = document.createElementNS(ns, 'svg'); svg.setAttribute('viewBox', '0 0 800 28'); svg.setAttribute('role', 'img'); svg.setAttribute('aria-label', 'Output tokens by turn. Click a turn to inspect it.');
    const width = 800 / values.length;
    values.forEach((turn, i) => {
      const rect = document.createElementNS(ns, 'rect'), height = Math.max(3, (turn.model.data.usage?.output_tokens || 0) / max * 24);
      for (const [key, value] of Object.entries({ x: i * width + 1, y: 27 - height, width: Math.max(1, width - 2), height, rx: 1 })) rect.setAttribute(key, String(value));
      rect.classList.add(turn.calls.some(callError) ? 'chart-warning' : 'chart-output'); rect.setAttribute('tabindex', '0'); rect.setAttribute('role', 'button'); rect.setAttribute('aria-label', `Inspect turn ${turn.n}`);
      const title = document.createElementNS(ns, 'title'); title.textContent = `Turn ${turn.n} · ${number(turn.model.data.usage?.output_tokens)} output tokens`; rect.append(title);
      const select = () => { ui.expanded.add(turn.key); ui.selectedTurn = turn.key; ui.follow = false; traceSignature = ''; renderTrace(); listRow(turn.key)?.scrollIntoView({ block: 'nearest' }); inspect(turn.model.seq, 'answer', `Turn ${turn.n}`, turn.key); };
      rect.addEventListener('click', select); rect.addEventListener('keydown', e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); select(); } }); svg.append(rect);
    }); target.append(svg);
  }
  function listRow(key) { return [...document.querySelectorAll('.turn-row')].find(n => n.dataset.key === key); }
  function renderReview() {
    if (ui.tab !== 'changes') return;
    const review = state?.review; $('review-empty').hidden = !!review; $('review-content').hidden = !review;
    $('load-review').hidden = !state?.run?.reviewable || state?.run?.owned;
    if (!review) return;
    const signature = JSON.stringify([review.id, review.selectedFile, review.busy, review.error, review.files]);
    if (signature === reviewSignature) return; reviewSignature = signature;
    const accepted = review.files.filter(f => f.status === 'accepted').length, pending = review.files.filter(f => ['pending', 'unsaved'].includes(f.status)), conflicts = review.files.filter(f => f.status === 'conflict').length;
    text('review-title', accepted === review.files.length ? 'Changes accepted' : 'Review changes');
    text('review-description', accepted === review.files.length ? `${accepted} file${accepted === 1 ? '' : 's'} saved to your project.` : `${review.files.length} file${review.files.length === 1 ? '' : 's'} · ${accepted} accepted${conflicts ? ` · ${conflicts} changed in your workspace` : ''}`);
    text('review-verdict', state.run?.noteSources ? 'Translation proposal' : review.verified ? 'Verified candidate' : 'Not certified'); $('review-verdict').className = `badge ${review.verified ? 'success' : 'warning'}`;
    const fileList = $('review-files'); fileList.replaceChildren();
    for (const f of review.files) {
      const b = button('', () => reviewAction('reviewFile', { file: f.file }), `review-file ${review.selectedFile === f.file ? 'active' : ''}`);
      b.append(el('span', ['accepted', 'unchanged'].includes(f.status) ? '✓' : f.status === 'conflict' ? '!' : '◇', `file-state ${f.status}`), el('span', f.file, 'file-name'), el('span', `+${f.added} −${f.removed}`, 'file-stat')); b.title = `${f.file} · ${f.status}`; fileList.append(b);
    }
    const f = review.selected; if (!f) return;
    text('diff-filename', f.file); text('diff-stats', `+${f.added} −${f.removed}`);
    const rows = $('diff-lines'); rows.replaceChildren();
    for (const line of f.rows || []) {
      const row = el('tr', null, `diff-${line.kind}`); row.append(el('td', line.oldLine ?? '', 'line-number'), el('td', line.newLine ?? '', 'line-number'), el('td', line.kind === 'add' ? '+' : line.kind === 'remove' ? '−' : '', 'line-sign'), el('td', line.text, 'line-text')); rows.append(row);
    }
    $('diff-note').hidden = !f.truncated; text('diff-note', 'This preview is abbreviated. Full comparison opens read-only plaintext snapshots.');
    $('review-error').hidden = !review.error; text('review-error', review.error || '');
    refreshReview.hidden = !review.error && !conflicts;
    discardChanges.hidden = review.files.some(f => ['accepted', 'unsaved'].includes(f.status)); discardChanges.disabled = !!review.busy;
    const canAccept = ['pending', 'unsaved'].includes(f.status);
    $('accept-file').hidden = !canAccept; $('accept-file').disabled = !!review.busy;
    text('accept-file', review.busy ? 'Saving…' : f.status === 'unsaved' ? 'Save changes' : review.files.length > 1 ? 'Accept file & save' : 'Accept & save');
    $('accept-all').hidden = pending.length < 2; $('accept-all').disabled = !!review.busy;
    $('undo-review').hidden = !review.files.some(f => f.acceptedHere && f.status === 'accepted'); $('undo-review').disabled = !!review.busy;
    $('open-reviewed-file').hidden = !['accepted', 'unchanged', 'unsaved', 'conflict'].includes(f.status);
    const next = f.status === 'conflict' ? 'Your file changed after this task started. Automatic acceptance is disabled for this file.' : f.status === 'accepted' ? 'Saved. You can keep working in your Lean file or undo these changes here.' : f.status === 'unchanged' ? 'This file already matches the candidate. Nothing to apply.' : f.status === 'unsaved' ? 'The candidate is in your editor. Save it to finish.' : 'Review the highlighted changes, then accept and save them here.';
    text('review-next', next);
  }
  function render() {
    if (!state) return;
    renderHistory(); renderHome();
    document.querySelector('.task-heading').hidden = ['home', 'runs'].includes(ui.tab);
    text('session-label', state.run?.title || state.run?.workflow || 'New task');
    const run = state.run;
    text('task-title', run ? (run.title || run.prompt || run.workflow).replace(/\s+/g, ' ').slice(0, 120) : 'New task');
    text('task-meta', run ? `${run.workflow} · ${(run.files || []).join(', ') || 'Saved trajectory'}` : 'Your project · your model');
    const verified = state.agents?.some(a => a.status === 'verified');
    text('run-status', !run ? 'Ready' : run.owned ? run.status === 'stopping' ? 'Saving progress' : 'Running' : verified && !run.imported ? 'Verified' : run.status === 'completed' ? 'Complete' : run.status);
    $('run-status').className = `badge ${run?.owned ? 'running' : verified && !run?.imported ? 'success' : ''}`;
    $('stop-task').hidden = !run?.owned; $('expand-editor').hidden = !sidebar;
    text('trace-count', state.tools || ''); text('changes-count', state.review?.files?.filter(f => f.status === 'pending').length || '');
    document.querySelectorAll('[data-tab]').forEach(b => { b.classList.toggle('active', b.dataset.tab === ui.tab); b.setAttribute('aria-selected', String(b.dataset.tab === ui.tab)); b.tabIndex = b.dataset.tab === ui.tab ? 0 : -1; });
    for (const tab of ['home', 'runs', 'task', 'trace', 'changes']) $(`${tab}-view`).hidden = tab !== ui.tab;
    if (!$('workflow').options.length) {
      for (const w of state.workflows || []) { const option = el('option', w.name); option.value = w.name; option.title = w.description; $('workflow').append(option); }
      $('workflow').value = remembered.workflow || 'autoprove'; $('scope').value = remembered.scope || 'file';
    }
    $('composer').hidden = ['home', 'runs'].includes(ui.tab) || (ui.tab !== 'task' && !sidebar);
    renderTask(); renderTrace(); renderReview(); updateComposer();
    const phase = state.agents?.find(a => !a.parent)?.phase || run?.status || 'Ready'; text('announcement', phase);
  }
  window.addEventListener('message', event => {
    const message = event.data;
    if (message?.type === 'state') {
      const changed = state?.selected !== message.selected;
      if (changed) { ui.expanded.clear(); ui.selectedTurn = ''; ui.detail = null; $('inspector').hidden = true; ui.continueFrom = false; taskSignature = ''; traceSignature = ''; reviewSignature = ''; if (ui.pending && message.run) { $('prompt').value = ''; persist(); } }
      if (message.run?.owned || message.run?.status !== state?.run?.status) ui.pending = false;
      state = message; render();
    } else if (message?.type === 'historyDeleted') { for (const id of message.ids || []) checkedRuns.delete(id); historySignature = ''; renderHistory();
    } else if (message?.type === 'navigate') chooseTab(message.tab);
    else if (message?.type === 'composeWorkflow') {
      const prompts = { autoprove: 'Complete the proof holes in this file without changing the theorem statements.', formalize: 'Formalize the following mathematical claim: ', draft: 'Draft Lean declarations for the following mathematical argument: ', refactor: 'Improve this proof while preserving the theorem statements.', learn: 'Explain this Lean file and its main proof ideas.' };
      $('workflow').value = message.workflow;
      if (!$('prompt').value.trim()) $('prompt').value = prompts[message.workflow] || '';
      chooseTab('task'); $('prompt').focus(); updateComposer(); persist();
    }
    else if (message?.type === 'scopeMismatch') { ui.pending = false; text('error-text', message.message); $('error-open-proof').hidden = false; $('error-banner').hidden = false; updateComposer(); }
    else if (message?.type === 'taskReady') { ui.pending = false; updateComposer(); }
    else if (message?.type === 'error') { $('error-open-proof').hidden = true; ui.pending = false; text('error-text', message.message); $('error-banner').hidden = false; updateComposer(); }
    else if (message?.type === 'detail' && message.requestId === detailRequest && message.runId === state?.selected) {
      text('inspector-title', message.title); $('inspector-body').replaceChildren(el('pre', message.text, 'detail-text'));
      if (message.truncated) $('inspector-body').append(el('p', 'Preview abbreviated.', 'muted'), button('Open full record ↗', () => send('record', { seq: message.seq }), 'text-button'));
    }
  });
  send('ready');
})();
