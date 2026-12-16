"""Run the judge on every published Batch 3 AI answer and compare with the human referees.

    python3 -I calibrate.py [--version v1] [--effort high] [--workers 10]
"""
import argparse
import json
import math
import statistics
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import human_scores  # noqa: E402
import judge  # noqa: E402

DATA = human_scores.DATA
SYSTEMS = ['astra', 'humanize', 'merlean', 'proofcouncil', 'siege']


def answers():
    for n in range(1, 11):
        p = f'problem-{n:02d}'
        for s in SYSTEMS:
            path = DATA / 'batch-3-AI-solutions' / p / f'{s}.tex'
            if path.is_file():
                yield p, s, path


def grade_one(item, out_dir, effort, system):
    p, s, path = item
    out = out_dir / f'{p}-{s}.json'
    if out.is_file():
        return json.loads(out.read_text())
    problem = (DATA / 'batch-3-problems' / p / 'problem.tex').read_text()
    solution = (DATA / 'batch-3-human-solution' / p / 'human-solution.tex').read_text()
    try:
        grade = judge.judge(problem, solution, path.read_text(), system=system, effort=effort)
    except Exception as error:  # Logged and retried on the next run.
        print(f'{p}/{s}: {type(error).__name__}: {error}', file=sys.stderr, flush=True)
        return None
    out.write_text(json.dumps(grade, indent=1) + '\n')
    print(f'{p}/{s}: judge {grade["correctness"]:+.1f} ({grade["seconds"]}s)', flush=True)
    return grade


def rank(xs):
    order = sorted(range(len(xs)), key=lambda i: xs[i])
    ranks = [0.0] * len(xs)
    i = 0
    while i < len(order):
        j = i
        while j + 1 < len(order) and xs[order[j + 1]] == xs[order[i]]:
            j += 1
        for k in range(i, j + 1):
            ranks[order[k]] = (i + j) / 2 + 1
        i = j + 1
    return ranks


def pearson(xs, ys):
    mx, my = statistics.mean(xs), statistics.mean(ys)
    sx = math.sqrt(sum((x - mx) ** 2 for x in xs))
    sy = math.sqrt(sum((y - my) ** 2 for y in ys))
    return sum((x - mx) * (y - my) for x, y in zip(xs, ys)) / (sx * sy)


def sign(x, eps=1e-9):
    return 0 if abs(x) < eps else (1 if x > 0 else -1)


def report(rows, version):
    lines = [f'Judge calibration ({version}): {len(rows)} answers with a human correctness score.', '']
    lines.append('| System | Answers | Human mean | Judge mean | Human correct (>=0.5) | Judge correct |')
    lines.append('|---|---|---|---|---|---|')
    for s in SYSTEMS:
        r = [x for x in rows if x['system'] == s]
        if not r:
            continue
        hm = statistics.mean(x['human'] for x in r)
        jm = statistics.mean(x['judge'] for x in r)
        lines.append(f'| {s} | {len(r)} | {hm:+.2f} | {jm:+.2f} | {sum(x["human"] >= 0.5 for x in r)} | '
                     f'{sum(x["judge"] >= 0.5 for x in r)} |')
    h = [x['human'] for x in rows]
    j = [x['judge'] for x in rows]
    neg = [x for x in rows if x['human'] < 0]
    stats = {
        'pearson': pearson(h, j), 'spearman': pearson(rank(h), rank(j)),
        'sign_agreement': sum(sign(a) == sign(b) for a, b in zip(h, j)) / len(rows),
        'correct_agreement': sum((a >= 0.5) == (b >= 0.5) for a, b in zip(h, j)) / len(rows),
        'mae': statistics.mean(abs(a - b) for a, b in zip(h, j)),
        'human_negative': len(neg),
        'judge_higher_on_human_negative': sum(x['judge'] > x['human'] for x in neg),
        'judge_nonnegative_on_human_negative': sum(x['judge'] >= 0 for x in neg),
        'judge_correct_on_human_not_correct': sum(x['judge'] >= 0.5 and x['human'] < 0.5 for x in rows),
        'judge_not_correct_on_human_correct': sum(x['judge'] < 0.5 and x['human'] >= 0.5 for x in rows),
    }
    lines += ['', 'Agreement:']
    lines.append(f'- Pearson {stats["pearson"]:.2f}, Spearman {stats["spearman"]:.2f}, mean absolute error '
                 f'{stats["mae"]:.2f}.')
    lines.append(f'- Same sign (positive, zero, negative): {stats["sign_agreement"]:.0%}. Same "correct" call '
                 f'(>=0.5): {stats["correct_agreement"]:.0%}.')
    lines.append(f'- Humans scored {stats["human_negative"]} answers negative. The judge scored '
                 f'{stats["judge_higher_on_human_negative"]} of them higher than the humans, and '
                 f'{stats["judge_nonnegative_on_human_negative"]} of them at 0 or above.')
    lines.append(f'- Judge "correct" but humans not: {stats["judge_correct_on_human_not_correct"]}. '
                 f'Humans "correct" but judge not: {stats["judge_not_correct_on_human_correct"]}.')
    lines += ['', '| Answer | Human | Judge |', '|---|---|---|']
    for x in rows:
        flag = ' (judge more lenient)' if x['judge'] > x['human'] + 0.25 else (
            ' (judge stricter)' if x['judge'] < x['human'] - 0.25 else '')
        lines.append(f'| {x["problem"]}/{x["system"]} | {x["human"]:+.2f} | {x["judge"]:+.1f}{flag} |')
    return '\n'.join(lines) + '\n', stats


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--version', default='v1')
    parser.add_argument('--effort', default='high')
    parser.add_argument('--workers', type=int, default=10)
    parser.add_argument('--system-file', type=Path, help='judge system prompt override')
    parser.add_argument('--reverse', action='store_true', help='work from the last answer (for a second process)')
    args = parser.parse_args()
    system = args.system_file.read_text() if args.system_file else judge.SYSTEM
    judge.PROMPT_VERSION = args.version
    out_dir = HERE / 'calib' / args.version
    out_dir.mkdir(parents=True, exist_ok=True)
    items = list(answers())
    work = items[::-1] if args.reverse else items
    start = time.time()
    with ThreadPoolExecutor(args.workers) as pool:
        done = dict(zip(map(tuple, ((p, s) for p, s, _ in work)), pool.map(lambda it: grade_one(it, out_dir, args.effort, system), work)))
    grades = [done[(p, s)] for p, s, _ in items]
    human = human_scores.all_scores()
    rows = []
    for (p, s, _), g in zip(items, grades):
        hs = human.get(f'{p}/{s}', {}).get('correctness')
        if g is None or hs is None:
            continue
        rows.append({'problem': p, 'system': s, 'human': hs, 'judge': g['correctness'],
                     'human_exposition': human[f'{p}/{s}']['exposition'], 'judge_exposition': g['exposition'],
                     'human_attribution': human[f'{p}/{s}']['attribution'], 'judge_attribution': g['attribution']})
    text, stats = report(rows, args.version)
    (HERE / f'calibration-{args.version}.md').write_text(text)
    (HERE / f'calibration-{args.version}.json').write_text(json.dumps({'stats': stats, 'rows': rows}, indent=1) + '\n')
    print(text)
    print(f'missing: {sum(g is None for g in grades)} of {len(items)}; {time.time() - start:.0f}s')


if __name__ == '__main__':
    main()
