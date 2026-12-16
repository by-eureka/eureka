"""Judge the answered problems of a running rehearsal (calibrated judge), caching per problem.

    python3 -I early_grade.py RUN_DIR     (RUN_DIR/output has records/*.json and problem-NN.tex)
"""
import json, sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
EVAL = Path(__file__).resolve().parents[1] / 'eval'
sys.path.insert(0, str(EVAL))
import judge, oneshot  # noqa: E402
DATA = oneshot.DATA / 'batch-3'
run = Path(sys.argv[1]); out = run / 'output'
def go(rec):
    d = json.loads(rec.read_text()); p = d['problem']; cache = run / f'early-grade-{p}.json'
    if d.get('answer') not in ('proved', 'partial'):
        return p, d.get('answer'), 0.0
    if cache.is_file():
        return p, d['answer'], json.loads(cache.read_text())['correctness']
    g = judge.judge((DATA/'batch-3-problems'/p/'problem.tex').read_text(), (DATA/'batch-3-human-solution'/p/'human-solution.tex').read_text(),
                    (out/f'{p}.tex').read_text(), system=judge.SYSTEM, effort='high')
    cache.write_text(json.dumps(g, indent=1) + '\n')
    return p, d['answer'], g['correctness']
with ThreadPoolExecutor(8) as pool:
    rows = sorted(pool.map(go, sorted(out.glob('records/*.json'))))
for r in rows: print(*r)
print('answered', sum(r[1] in ('proved', 'partial') for r in rows), 'sum', sum(r[2] for r in rows), 'avg over 10', round(sum(r[2] for r in rows) / 10, 3))
