import { reviewDiff } from '../src/review';
export function workbenchState(count = 120): any {
  const timestamp = Date.UTC(2026, 11, 1, 15, 0, 0);
  const turns = Array.from({ length: count }, (_, i) => {
    const n = i + 1, error = n % 17 === 0, name = n % 9 === 0 ? 'apply_patch' : n % 3 === 0 ? 'read_file' : 'lean_sync';
    const data = { name, arguments: JSON.stringify({ path: 'Demo.lean' }), output: error ? 'ERROR: unknown tactic' : 'Lean check completed.', ms: 140, summary: name === 'lean_sync' ? { errors: error ? 1 : 0, warnings: 0, path: 'Demo.lean', diagnostics: error ? [{ line: 3, severity: 'error', message: 'Unknown tactic' }] : [] } : name === 'apply_patch' ? { paths: ['Demo.lean'], added: 2, removed: 2 } : { path: 'Demo.lean' }, error };
    return { key: `attempt-000001#${n}`, attempt: n % 5 === 0 ? 'attempt-000002' : 'attempt-000001', n, ts: timestamp + n * 15000,
      model: { seq: n * 3, data: { text: 'I will check the current proof obligations and use the available lemmas.', ms: 4200, usage: { input_tokens: 1500, output_tokens: 75 + n % 11 * 90, reasoning_tokens: 30 } } },
      calls: [{ name, start: { seq: n * 3 + 1, data }, end: { seq: n * 3 + 2, data } }], marks: [], spawned: n === 2 ? ['auxiliary lemma'] : [], waits: n % 7 === 0 ? 3 : 0, waitMs: 120,
    };
  });
  return { type: 'state', selected: 'run-1', runs: [{ id: 'run-1', prompt: 'Prove the two arithmetic lemmas without changing their statements.', workflow: 'autoprove', model: 'deepseek-flash', started: timestamp, status: 'completed' }],
    context: { file: 'Demo.lean', selection: '3–6', model: 'deepseek-flash', connected: true, runtimeReady: true, trusted: true },
    workflows: [{ name: 'autoprove', description: 'Complete the configured proofs' }, { name: 'learn', description: 'Explain the source' }, { name: 'formalize', description: 'Translate a claim into Lean' }],
    run: { prompt: 'Prove the two arithmetic lemmas without changing their statements.', workflow: 'autoprove', model: 'deepseek-flash', status: 'completed', owned: false, reviewable: true, files: ['Demo.lean'] },
    events: count * 3, tools: count, totalTurns: count, filter: 'all', historical: false, hasEarlier: true, droppedEvents: 4000, usage: { input_tokens: 245300, cached_input_tokens: 185400, output_tokens: 12740, reasoning_tokens: 8300 },
    agents: [{ id: 'attempt-000001', label: 'lead', role: 'Lead', status: 'verified', turns: count, phase: 'verified', hasCandidate: true }, { id: 'attempt-000002', parent: 'attempt-000001', label: 'auxiliary lemma', role: 'Subagent', status: 'finished', turns: 18, phase: 'finished', hasCandidate: true }], turns, review: null,
  };
}
export function reviewState(): any {
  const state = workbenchState(8);
  const before = 'namespace Demo\n\ntheorem add_comm_nat (a b : Nat) : a + b = b + a := by\n  sorry\n\ntheorem two_mul_eq (n : Nat) : 2 * n = n + n := by\n  sorry\n\nend Demo\n';
  const after = before.replace('  sorry', '  exact Nat.add_comm a b').replace('  sorry', '  exact Nat.two_mul n');
  const preview = reviewDiff(before, after), file = { file: 'Demo.lean', status: 'pending', acceptedHere: false, ...preview };
  state.review = { id: 'review-1', runId: 'run-1', agentId: 'attempt-000001', agentLabel: 'lead', verified: true, busy: false, selectedFile: file.file, files: [file], selected: file };
  return state;
}
