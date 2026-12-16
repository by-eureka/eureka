"""Grade saved rehearsal drafts with the calibrated judge (default judge.SYSTEM, effort high).

    python3 -I grade_drafts.py DRAFT_DIR    (DRAFT_DIR has x/<...>/problem-NN/run-1/round-R/.../attempt-00000K/candidate/Writeup.tex and verdicts.txt)
"""
import json, re, sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
EVAL = Path(__file__).resolve().parents[1] / 'eval'
sys.path.insert(0, str(EVAL))
import judge, oneshot  # noqa: E402
DATA = oneshot.DATA / 'batch-3'
root = Path(sys.argv[1])
cache = root / 'grades'; cache.mkdir(exist_ok=True)
jobs = []
for w in sorted(root.glob('x/**/candidate/Writeup.tex')):
    m = re.search(r'(problem-\d\d)/run-1/round-(\d+)/.*attempt-0*(\d+)/candidate', str(w))
    jobs.append((m.group(1), int(m.group(2)), int(m.group(3)), w))
def go(j):
    p, r, a, w = j
    out = cache / f'{p}-r{r}-a{a}.json'
    if out.is_file():
        return
    try:
        g = judge.judge((DATA / 'batch-3-problems' / p / 'problem.tex').read_text(),
                        (DATA / 'batch-3-human-solution' / p / 'human-solution.tex').read_text(),
                        w.read_text(), system=judge.SYSTEM, effort='high')
    except Exception as e:
        print(p, r, a, type(e).__name__, e, file=sys.stderr, flush=True); return
    out.write_text(json.dumps(g, indent=1) + '\n')
    print(p, r, a, g['correctness'], flush=True)
with ThreadPoolExecutor(10) as pool:
    list(pool.map(go, jobs))
print('done', len(jobs))
