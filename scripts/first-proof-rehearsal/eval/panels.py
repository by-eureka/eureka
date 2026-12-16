"""Referee panels: a write-up passes only if every referee in the panel accepts it.

    python3 -I panels.py [--variants v1,adversarial] [--size 2]

Counts true accepts on the 10 human-correct answers and false accepts on the 10
human-negative (Humanize) answers, per model and for every 1- and 2-model panel.
"""
import argparse
import itertools
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent
DIRS = {'v1': HERE / 'referee', 'adversarial': HERE / 'referee-adversarial'}


def load(variant):
    out = {}
    for f in DIRS[variant].glob('*/*.json'):
        r = json.loads(f.read_text())
        if r['kind'] in ('correct', 'wrong'):
            out.setdefault(r['model'], {})[(r['kind'], r['problem'])] = r['verdict'] == 'accept'
    return {m: v for m, v in out.items() if len(v) == 20}


def panel(votes, members):
    keys = [(k, f'problem-{n:02d}') for k in ('correct', 'wrong') for n in range(1, 11)]
    passed = {key: all(votes[m][key] for m in members) for key in keys}
    return (sum(passed[('correct', f'problem-{n:02d}')] for n in range(1, 11)),
            sum(passed[('wrong', f'problem-{n:02d}')] for n in range(1, 11)))


def table(variants, size):
    rows = []
    for variant in variants:
        votes = load(variant)
        for k in range(1, size + 1):
            for members in itertools.combinations(sorted(votes), k):
                true, false = panel(votes, members)
                rows.append({'variant': variant, 'panel': ' + '.join(members), 'size': k, 'true': true, 'false': false})
    return rows


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--variants', default='v1,adversarial')
    parser.add_argument('--size', type=int, default=2)
    args = parser.parse_args()
    rows = table(args.variants.split(','), args.size)
    rows.sort(key=lambda r: (r['variant'], r['size'], r['false'], -r['true']))
    lines = ['| Prompt | Panel | True accepts (of 10 correct) | False accepts (of 10 wrong) |', '|---|---|---|---|']
    lines += [f'| {r["variant"]} | {r["panel"]} | {r["true"]} | {r["false"]} |' for r in rows]
    text = '\n'.join(lines) + '\n'
    (HERE / 'panels.md').write_text(text)
    (HERE / 'panels.json').write_text(json.dumps(rows, indent=1) + '\n')
    print(text)


if __name__ == '__main__':
    main()
