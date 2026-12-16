"""Grade every one-shot answer with the judge and write the per-model baseline table.

    python3 -I grade_oneshot.py [--version v1] [--effort high] [--workers 12]
"""
import argparse
import json
import statistics
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import judge  # noqa: E402
import oneshot  # noqa: E402

DATA = oneshot.DATA / 'batch-3'
PROBLEMS = [f'problem-{n:02d}' for n in range(1, 11)]


def grade(model, problem, version, effort, system):
    folder = HERE / 'oneshot' / model / problem
    out = folder / f'grade-{version}.json'
    if out.is_file():
        return json.loads(out.read_text())
    if not (folder / 'meta.json').is_file():
        return None
    answer = (folder / 'answer.tex').read_text()
    try:
        g = judge.judge((DATA / 'batch-3-problems' / problem / 'problem.tex').read_text(),
                        (DATA / 'batch-3-human-solution' / problem / 'human-solution.tex').read_text(),
                        answer, system=system, effort=effort)
    except Exception as error:
        print(f'{model} {problem}: {type(error).__name__}: {error}', file=sys.stderr, flush=True)
        return None
    out.write_text(json.dumps(g, indent=1) + '\n')
    print(f'{model} {problem}: {g["correctness"]:+.1f}', flush=True)
    return g


def table(version, models):
    lines = ['| Model | Answers | Avg correctness (over 10) | Correct (>=0.5) | Negative | Truncated | '
             'Completion tokens (sum) | Reasoning chars (sum) | Wall time per answer (median, max) |',
             '|---|---|---|---|---|---|---|---|---|']
    rows = []
    for model in models:
        grades, metas = [], []
        for p in PROBLEMS:
            folder = HERE / 'oneshot' / model / p
            if (folder / f'grade-{version}.json').is_file():
                grades.append(json.loads((folder / f'grade-{version}.json').read_text()))
                metas.append(json.loads((folder / 'meta.json').read_text()))
        if not grades:
            continue
        c = [g['correctness'] for g in grades]
        secs = [m['seconds'] for m in metas]
        row = {'model': model, 'answers': len(c), 'avg10': sum(c) / 10, 'correct': sum(x >= 0.5 for x in c),
               'negative': sum(x < 0 for x in c), 'truncated': sum(m['finish_reason'] == 'length' for m in metas),
               'completion_tokens': sum((m['usage'] or {}).get('completion_tokens') or 0 for m in metas),
               'reasoning_chars': sum(m['reasoning_chars'] for m in metas),
               'median_s': statistics.median(secs), 'max_s': max(secs), 'scores': c}
        rows.append(row)
        lines.append(f'| {model} | {row["answers"]} | {row["avg10"]:+.2f} | {row["correct"]} | {row["negative"]} | '
                     f'{row["truncated"]} | {row["completion_tokens"]:,} | {row["reasoning_chars"]:,} | '
                     f'{row["median_s"] / 60:.0f} min, {row["max_s"] / 60:.0f} min |')
    return '\n'.join(lines) + '\n', rows


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--version', default='v1')
    parser.add_argument('--effort', default='high')
    parser.add_argument('--workers', type=int, default=12)
    parser.add_argument('--system-file', type=Path)
    parser.add_argument('--models', default=','.join(oneshot.MODELS))
    parser.add_argument('--suffix', default='', help='for the table file name, e.g. -strong')
    args = parser.parse_args()
    models = args.models.split(',')
    system = args.system_file.read_text() if args.system_file else judge.SYSTEM
    judge.PROMPT_VERSION = args.version
    jobs = [(m, p) for m in models for p in PROBLEMS]
    with ThreadPoolExecutor(args.workers) as pool:
        list(pool.map(lambda j: grade(j[0], j[1], args.version, args.effort, system), jobs))
    text, rows = table(args.version, models)
    name = f'baselines-{args.version}{args.suffix}'
    (HERE / f'{name}.md').write_text(text)
    (HERE / f'{name}.json').write_text(json.dumps(rows, indent=1) + '\n')
    print(text)


if __name__ == '__main__':
    main()
