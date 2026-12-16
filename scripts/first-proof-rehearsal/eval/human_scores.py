"""Parse Batch 3 referee scores: correctness, exposition, attribution per answer."""
import json, re, statistics, sys
from pathlib import Path
DATA = Path.home() / 'work/collab/data/batch-3'
AXES = [('correctness', r'\\paragraph\{Correctness'), ('exposition', r'\\paragraph\{Exposition'),
        ('attribution', r'\\paragraph\{Attribution')]

NUM = re.compile(r'(-?)\s*(\d+(?:\.\d+)?|\.\d+)')


def parse(path):
    """The review part has three `Score` lines: correctness, exposition, attribution."""
    text = path.read_text(errors='replace').split('\\section{Submission with inline comments}')[0]
    lines = re.findall(r'Score\s*:?([^\n]*)', text)[:3]
    values = []
    for line in lines:
        m = NUM.search(line.replace('\\textcolor{red}', ''))
        values.append(float(m.group(1) + m.group(2)) if m else None)
    values += [None] * (3 - len(values))
    return dict(zip([a for a, _ in AXES], values))

def all_scores():
    rows = {}
    for d in sorted((DATA / 'batch-3-reviews').glob('problem-*/*')):
        reviews = [parse(p) for p in sorted(d.glob('reviewer-*.tex'))]
        avg = {a: statistics.mean([r[a] for r in reviews if r[a] is not None]) if any(r[a] is not None for r in reviews) else None
               for a, _ in AXES}
        rows[f'{d.parent.name}/{d.name}'] = {'reviews': reviews, **avg}
    return rows

if __name__ == '__main__':
    rows = all_scores()
    json.dump(rows, open(Path(__file__).parent / 'human_scores.json', 'w'), indent=1)
    by = {}
    for k, v in rows.items():
        by.setdefault(k.split('/')[1], []).append(v['correctness'])
    for s, xs in sorted(by.items()):
        print(s, len(xs), 'mean over 10 (blank=0):', round(sum(xs) / 10, 3), 'correct:', sum(x >= 0.5 for x in xs))
    missing = [k for k, v in rows.items() if any(r[a] is None for r in v['reviews'] for a, _ in AXES)]
    print('missing', missing)
