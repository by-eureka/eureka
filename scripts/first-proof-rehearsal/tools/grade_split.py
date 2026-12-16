"""Judge every draft that reached the panel and got at least one accept but not all (from records + a saved writeup tree).

    python3 -I grade_split.py RUN_DIR    (RUN_DIR/output/records, RUN_DIR/x/**/<problem>/run-1/... saved writeups)
"""
import json, re, sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
EVAL = Path(__file__).resolve().parents[1] / 'eval'
sys.path.insert(0, str(EVAL))
import judge, oneshot  # noqa: E402
DATA = oneshot.DATA / 'batch-3'
run = Path(sys.argv[1]); cache = run / 'split-grades'; cache.mkdir(exist_ok=True)
saved = {str(p).split('/x/', 1)[1].lstrip('./').split('/', 1)[1] if False else None for p in []}
tree = {}
for w in run.glob('x/**/candidate/Writeup.tex'):
    m = re.search(r'(problem-\d\d/run-1/.*)$', str(w))
    if m: tree[m.group(1)] = w
jobs = []
for rec in sorted((run / 'output/records').glob('*.json')):
    d = json.loads(rec.read_text())
    for r in d['rounds']:
        for c in r['candidates']:
            v = c.get('verdicts') or []
            n = sum(x == 'accept' for x in v)
            if 0 < n < len(v):
                key = re.search(r'(problem-\d\d/run-1/.*)$', c['writeup']).group(1)
                jobs.append((d['problem'], r['round'], c['attempt'], v, c.get('referee_models'), tree.get(key)))
def go(j):
    p, rnd, att, v, models, w = j
    if w is None or w.stat().st_size == 0:
        return (p, rnd, att, v, None)
    out = cache / f'{p}-r{rnd}-{att}.json'
    if not out.is_file():
        g = judge.judge((DATA/'batch-3-problems'/p/'problem.tex').read_text(), (DATA/'batch-3-human-solution'/p/'human-solution.tex').read_text(), w.read_text(), system=judge.SYSTEM, effort='high')
        out.write_text(json.dumps(g, indent=1) + '\n')
    return (p, rnd, att, v, json.loads(out.read_text())['correctness'])
with ThreadPoolExecutor(10) as pool:
    for row in pool.map(go, jobs):
        print(*row)
