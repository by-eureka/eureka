// Ported from eureka-web worker.py (normalize_event/tool_summary/turn_reasoning)
// and site/src/app/routes/Job.svelte (turn grouping). See THIRD_PARTY.md.
import * as fs from 'node:fs/promises';

export type Data = Record<string, any>;
export interface TraceEvent { seq: number; ts: number; attempt: string; event: string; turn?: number; data: Data; offset: number; length: number }
export interface Agent { id: string; label: string; role: string; status: string; phase: string; turns: number; usage: Usage; parent?: string; artifacts?: string; request?: string; response?: string; candidate?: string; note?: string }
export type Usage = { input_tokens: number; cached_input_tokens: number; output_tokens: number; reasoning_tokens: number };
export const emptyUsage = (): Usage => ({ input_tokens: 0, cached_input_tokens: 0, output_tokens: 0, reasoning_tokens: 0 });
const trims: Record<string, number> = { text: 4000, arguments: 6000, output: 6000, detail: 4000, last_message: 2000, note: 6000, error: 2000, reason: 1000 };
export const TRACE_LIMITS = { maxEvents: 1000, maxAgents: 128, maxLineBytes: 16 * 1024 * 1024 };
const count = (v: unknown): number => typeof v === 'number' && Number.isFinite(v) && v >= 0 ? v : 0;
function addUsage(a: Usage, b: Data = {}) { if (!b || typeof b !== 'object') return; for (const k of Object.keys(a) as (keyof Usage)[]) a[k] += count(b[k]); }
export function reasoningText(response: Data): string {
  const items = Array.isArray(response.items) ? response.items : Array.isArray(response.output) ? response.output : [];
  return items.filter((it: Data) => it?.type === 'reasoning').flatMap((it: Data) => [
    ...(Array.isArray(it.content) ? it.content : []), ...(Array.isArray(it.summary) ? it.summary : []),
  ]).map((c: Data) => typeof c?.text === 'string' ? c.text : '').filter(Boolean).join('\n');
}
export function toolSummary(name: string, argumentsText: string, output: string): Data | undefined {
  try {
    const a = JSON.parse(argumentsText || '{}');
    if (name === 'lean_check') {
      const results = JSON.parse(output || '[]');
      if (!Array.isArray(results)) return;
      const commands = results.slice(0, 40).map((r: Data) => ({ command: String(r.command ?? '').slice(0, 300), success: !!r.success,
        errors: (r.messages ?? []).filter((m: Data) => m.severity === 'error').slice(0, 3).map((m: Data) => String(m.text ?? m.message ?? '').slice(0, 400)) }));
      return { commands: commands.slice(0, 40), succeeded: commands.filter(c => c.success).length, total: results.length };
    }
    if (name === 'lean_sync') {
      const r = JSON.parse(output || '{}'), counts = r.diagnostics?.counts ?? {};
      return { errors: counts.error ?? 0, warnings: counts.warning ?? 0, total: counts.total ?? 0, path: r.path ?? a.path,
        diagnostics: (r.readiness?.blocking_diagnostics ?? []).slice(0, 20).map((d: Data) => ({ line: d.range?.start?.line, severity: d.severity, message: String(d.message ?? '').slice(0, 400) })) };
    }
    if (name === 'shell') return { exit: /--- exit status: (\d+) ---/.exec(output)?.[1] ?? null, command: String(a.command ?? '').slice(0, 400) };
    if (name === 'write_file') {
      const text = typeof a.content === 'string' ? a.content : '';
      return { path: a.path, bytes: Buffer.byteLength(text), sorries: (text.match(/\bsorry\b/g) ?? []).length, lines: text ? text.split('\n').length : 0 };
    }
    if (name === 'apply_patch') {
      const patch = String(a.patch ?? '');
      return { paths: [...patch.matchAll(/^\*\*\* Update File:\s*(\S+)/gm)].map(m => m[1]).slice(0, 20), added: patch.split('\n').filter(l => l.startsWith('+')).length, removed: patch.split('\n').filter(l => l.startsWith('-')).length };
    }
  } catch { /* Preserve raw tool output even when the summary is unavailable. */ }
}
function boundedValue(value: unknown, budget: { chars: number; nodes: number }, depth = 0): any {
  if (--budget.nodes < 0 || depth > 6) return '[omitted]';
  if (typeof value === 'string') {
    const limit = Math.max(0, Math.min(6000, budget.chars)); budget.chars -= Math.min(value.length, limit);
    return value.length > limit ? value.slice(0, limit) + '… [full record available]' : value;
  }
  if (!value || typeof value !== 'object') return value;
  if (Array.isArray(value)) return value.slice(0, 40).map(v => boundedValue(v, budget, depth + 1));
  const result = Object.create(null);
  for (const [key, child] of Object.entries(value).slice(0, 48)) {
    if (budget.nodes <= 0 || budget.chars <= 0) break;
    result[key.slice(0, 128)] = boundedValue(child, budget, depth + 1);
  }
  return result;
}
export function normalizeEvent(seq: number, event: Data, offset = 0, length = 0): TraceEvent {
  const data: Data = Object.create(null), budget = { chars: 16384, nodes: 256 };
  for (const [key, value] of Object.entries(event).slice(0, 48)) {
    if (['event', 'attempt', 'ts_ms', 'turn', 'artifacts', 'request', 'response', 'candidate', 'files'].includes(key)) continue;
    if (budget.chars <= 0 || budget.nodes <= 0) break;
    const cap = trims[key] ?? 6000;
    data[key.slice(0, 128)] = boundedValue(typeof value === 'string' && value.length > cap ? value.slice(0, cap) + '… [full record available]' : value, budget);
  }
  if (event.event === 'tool' || event.event === 'tool_start') data.summary = boundedValue(toolSummary(event.name, event.arguments, event.output ?? ''), budget);
  return { seq, ts: count(event.ts_ms), attempt: typeof event.attempt === 'string' ? event.attempt.slice(0, 256) : 'harness', event: String(event.event).slice(0, 128), turn: typeof event.turn === 'number' ? event.turn : undefined, data, offset, length };
}

/** Complete-line tailing, with inode/truncation detection, derived from trace_report.py. */
export class TraceReader {
  offset = 0;
  identity = '';
  seq = 0;
  malformed = 0;
  droppedEvents = 0;
  totalTools = 0;
  agentLimitReached = false;
  historyActive = false;
  historyEvents: TraceEvent[] = [];
  private historyCursor?: number;
  events: TraceEvent[] = [];
  agents = new Map<string, Agent>();
  usage = emptyUsage();
  parents = new Map<string, string>();
  error: string | undefined;
  private reading = false;
  private skipping = false;
  constructor(readonly file: string) {}
  private reset(identity: string) {
    this.offset = 0; this.seq = 0; this.malformed = 0; this.events = []; this.droppedEvents = 0; this.totalTools = 0; this.agentLimitReached = false; this.clearHistory();
    this.agents.clear(); this.parents.clear(); this.usage = emptyUsage(); this.identity = identity; this.skipping = false;
  }
  consume(raw: Data, offset = 0, length = 0) {
    const e = normalizeEvent(++this.seq, raw, offset, length);
    if (!['request_start', 'request_end'].includes(e.event)) { this.events.push(e); if (this.events.length > TRACE_LIMITS.maxEvents) { this.events.shift(); this.droppedEvents++; } }
    if (e.event === 'tool') this.totalTools++;
    if (e.event === 'child_spawn' && typeof raw.child === 'string' && this.parents.size < TRACE_LIMITS.maxAgents) {
      const childId = raw.child.slice(0, 256);
      this.parents.set(childId, e.attempt);
      const child = this.agents.get(childId); if (child) child.parent = e.attempt;
    }
    if (e.attempt === 'harness') return; // run_end repeats completed-turn usage.
    let agent = this.agents.get(e.attempt);
    if (!agent) {
      if (this.agents.size >= TRACE_LIMITS.maxAgents) { this.agentLimitReached = true; return; }
      agent = { id: e.attempt, label: e.attempt, role: '', status: 'unfinished', phase: 'starting', turns: 0, usage: emptyUsage(), parent: this.parents.get(e.attempt) };
      this.agents.set(e.attempt, agent);
    }
    switch (e.event) {
      case 'attempt_start': agent.label = String(raw.label ?? e.attempt).slice(0, 512); agent.role = String(raw.role ?? '').slice(0, 64); agent.artifacts = typeof raw.artifacts === 'string' ? raw.artifacts.slice(0, 4096) : undefined; break;
      case 'model_start': agent.phase = 'waiting for model'; agent.request = typeof raw.request === 'string' ? raw.request.slice(0, 4096) : undefined; agent.turns = Math.max(agent.turns, count(raw.turn)); break;
      case 'model': case 'compaction_model':
        addUsage(agent.usage, raw.usage); addUsage(this.usage, raw.usage); agent.phase = 'deciding'; agent.response = typeof raw.response === 'string' ? raw.response.slice(0, 4096) : undefined;
        if (e.event === 'model') agent.turns = Math.max(agent.turns, count(raw.turn));
        break;
      case 'tool_start': agent.phase = `tool: ${String(raw.name ?? 'unknown').slice(0, 128)}`; break;
      case 'tool': agent.phase = 'working'; break;
      case 'verification_start': agent.phase = 'independent Lean verification'; agent.status = 'verifying'; break;
      case 'compaction_start': agent.phase = 'compacting context'; break;
      case 'request_retry': agent.phase = 'retrying model request'; break;
      case 'agent_error': agent.phase = 'error'; break;
      case 'attempt_end': agent.status = String(raw.status ?? raw.verdict ?? 'finished').slice(0, 128); agent.phase = agent.status; agent.candidate = typeof raw.candidate === 'string' ? raw.candidate.slice(0, 4096) : undefined; agent.note = typeof raw.note === 'string' ? raw.note.slice(0, 6000) : undefined; break;
    }
  }
  async read(): Promise<void> {
    if (this.reading) return;
    this.reading = true;
    let handle;
    try {
      handle = await fs.open(this.file, 'r');
      const stat = await handle.stat();
      const identity = `${stat.dev}:${stat.ino}`;
      if (identity !== this.identity || stat.size < this.offset) this.reset(identity);
      this.error = undefined;
      // Keep each refresh bounded. Partial lines are retried from their start.
      const size = Math.min(stat.size - this.offset, TRACE_LIMITS.maxLineBytes);
      if (!size) return;
      const buffer = Buffer.alloc(size);
      const { bytesRead } = await handle.read(buffer, 0, size, this.offset);
      let begin = 0;
      for (let i = 0; i < bytesRead; i++) {
        if (buffer[i] !== 10) continue;
        if (this.skipping) this.skipping = false;
        else {
          try {
            const raw = JSON.parse(buffer.subarray(begin, i).toString('utf8'));
            if (!raw || typeof raw !== 'object' || Array.isArray(raw) || typeof raw.event !== 'string') this.malformed++;
            else this.consume(raw, this.offset + begin, i - begin + 1);
          } catch { this.malformed++; }
        }
        begin = i + 1;
      }
      this.offset += begin;
      if (begin === 0 && bytesRead === TRACE_LIMITS.maxLineBytes) {
        if (!this.skipping) this.malformed++;
        this.skipping = true; this.offset += bytesRead;
      }
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'ENOENT') this.error = String(error);
    } finally { await handle?.close(); this.reading = false; }
  }
  get visibleEvents(): TraceEvent[] { return this.historyActive ? this.historyEvents : this.events; }
  get hasEarlier(): boolean { return (this.historyCursor ?? this.events[0]?.offset ?? 0) > 0; }
  clearHistory() { this.historyActive = false; this.historyEvents = []; this.historyCursor = undefined; }
  async previousPage(): Promise<void> {
    const end = this.historyCursor ?? this.events[0]?.offset ?? 0;
    if (!end) return;
    const start = Math.max(0, end - TRACE_LIMITS.maxLineBytes), handle = await fs.open(this.file, 'r');
    try {
      const stat = await handle.stat();
      if (`${stat.dev}:${stat.ino}` !== this.identity) throw new Error('Trace was replaced. Return to the live view.');
      const buffer = Buffer.alloc(end - start), { bytesRead } = await handle.read(buffer, 0, buffer.length, start);
      let begin = start ? buffer.indexOf(10) + 1 : 0;
      const events: TraceEvent[] = [];
      for (let i = begin; i < bytesRead; i++) {
        if (buffer[i] !== 10) continue;
        try {
          const raw = JSON.parse(buffer.subarray(begin, i).toString('utf8'));
          if (raw && typeof raw === 'object' && typeof raw.event === 'string' && !['request_start', 'request_end'].includes(raw.event)) {
            events.push(normalizeEvent(-(start + begin + 1), raw, start + begin, i - begin + 1));
            if (events.length > TRACE_LIMITS.maxEvents) events.shift();
          }
        } catch { /* Malformed or incomplete records cannot block historical paging. */ }
        begin = i + 1;
      }
      this.historyEvents = events; this.historyCursor = events[0]?.offset ?? start; this.historyActive = true;
    } finally { await handle.close(); }
  }
  async rawEvent(seq: number): Promise<Data> {
    const e = this.events.find(e => e.seq === seq) ?? this.historyEvents.find(e => e.seq === seq);
    if (!e?.length) throw new Error('Trace record is unavailable.');
    const handle = await fs.open(this.file, 'r');
    try {
      const stat = await handle.stat();
      if (`${stat.dev}:${stat.ino}` !== this.identity || stat.size < e.offset + e.length) throw new Error('Trace changed; refresh it before opening this record.');
      const buffer = Buffer.alloc(e.length);
      await handle.read(buffer, 0, e.length, e.offset);
      return JSON.parse(buffer.toString('utf8'));
    } finally { await handle.close(); }
  }
}

export interface Turn { key: string; attempt: string; n: number; ts: number; model?: TraceEvent; calls: { start?: TraceEvent; end?: TraceEvent; name: string }[]; spawned: string[]; marks: TraceEvent[]; startSeq: number; waits: number; waitMs: number }
export function groupTurns(events: TraceEvent[]): Turn[] {
  const out: Turn[] = [], byKey = new Map<string, Turn>(), openCalls = new Map<string, Turn['calls'][number]>(), current = new Map<string, number>();
  const turnOf = (attempt: string, n: number, e: TraceEvent) => {
    const key = `${attempt}#${n}`;
    let tr = byKey.get(key);
    if (!tr) { tr = { key, attempt, n, ts: e.ts, calls: [], spawned: [], marks: [], startSeq: e.seq, waits: 0, waitMs: 0 }; byKey.set(key, tr); out.push(tr); }
    return tr;
  };
  for (const e of events) {
    const a = e.attempt, d = e.data;
    if (e.event === 'model_start' || e.event === 'model') {
      current.set(a, e.turn ?? 0);
      const tr = turnOf(a, e.turn ?? 0, e);
      if (e.event === 'model') tr.model = e;
    } else if (e.event === 'tool_start') {
      const call = { start: e, name: String(d.name ?? 'tool') };
      turnOf(a, current.get(a) ?? 0, e).calls.push(call);
      openCalls.set(`${a}:${d.call_id}`, call);
    } else if (e.event === 'tool') {
      const key = `${a}:${d.call_id}`, call = openCalls.get(key);
      if (call) { call.end = e; openCalls.delete(key); }
      else turnOf(a, current.get(a) ?? 0, e).calls.push({ end: e, name: String(d.name ?? 'tool') });
    } else if (e.event === 'child_spawn') turnOf(a, current.get(a) ?? 0, e).spawned.push(String(d.label ?? d.child));
    else turnOf(a, e.event === 'attempt_start' ? 0 : current.get(a) ?? 0, e).marks.push(e);
  }
  for (const tr of out) {
    const waits = tr.calls.filter(c => c.name === 'wait_subagents');
    tr.waits = waits.length; tr.waitMs = waits.reduce((n, c) => n + count(c.end?.data.ms), 0);
    tr.calls = tr.calls.filter(c => c.name !== 'wait_subagents');
  }
  return out.sort((a, b) => a.startSeq < 0 && b.startSeq < 0 ? b.startSeq - a.startSeq : a.startSeq - b.startSeq);
}

/** Tail provider-visible streaming deltas using eureka-web's stream_activity format. */
export async function streamPreview(file: string): Promise<{ kind: string; text: string; bytes: number }> {
  const handle = await fs.open(file, 'r');
  try {
    const size = (await handle.stat()).size, start = Math.max(0, size - 65536), buffer = Buffer.alloc(size - start);
    const { bytesRead } = await handle.read(buffer, 0, buffer.length, start);
    const lines = buffer.subarray(0, bytesRead).toString('utf8').split('\n');
    if (start) lines.shift();
    let text = '', kind = '';
    for (const line of lines) {
      try {
        const row = JSON.parse(line), data = typeof row.data === 'string' ? JSON.parse(row.data) : row.data;
        if (typeof data?.type !== 'string') continue;
        if (data.type.endsWith('.delta')) kind = data.type;
        if (['response.reasoning_text.delta', 'response.reasoning_summary_text.delta', 'response.output_text.delta'].includes(data.type) && typeof data.delta === 'string') text += data.delta;
      } catch { /* A final line can still be in flight. */ }
    }
    return { kind: kind.includes('reasoning') ? 'provider-visible reasoning' : kind.includes('function_call') ? 'tool arguments' : 'output text', text: text.slice(-3000), bytes: size };
  } finally { await handle.close(); }
}
