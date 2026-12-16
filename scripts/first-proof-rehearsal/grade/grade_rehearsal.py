"""Grade a First Proof rehearsal output with the calibrated judge and compare with Batch 3.

    python3 -I grade_rehearsal.py OUTPUT [--version v1] [--effort high]

Answers the pipeline submitted (proved or partial) go to the judge with the official
solution. A "no solution" answer scores 0 on every axis, as First Proof scores a blank
or acknowledged-incomplete answer. Grades are cached in OUTPUT/../grades-VERSION/.
"""
import argparse
import json
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

EVAL = Path(__file__).resolve().parents[1] / 'eval'
sys.path.insert(0, str(EVAL))
import judge  # noqa: E402
import oneshot  # noqa: E402

DATA = oneshot.DATA / 'batch-3'
PROBLEMS = [f'problem-{n:02d}' for n in range(1, 11)]
BLANK = {'claim': 'none', 'correctness': 0.0, 'exposition': 0.0, 'attribution': 0.0, 'summary': 'No solution submitted.'}


def grade(output, cache, problem, effort, system):
    out = cache / f'{problem}.json'
    if out.is_file():
        return json.loads(out.read_text())
    record_path = output / 'records' / f'{problem}.json'
    record = json.loads(record_path.read_text()) if record_path.is_file() else {'answer': 'missing'}
    if record.get('answer') not in ('proved', 'partial'):
        g = dict(BLANK, answer=record.get('answer'))
    else:
        g = judge.judge((DATA / 'batch-3-problems' / problem / 'problem.tex').read_text(),
                        (DATA / 'batch-3-human-solution' / problem / 'human-solution.tex').read_text(),
                        (output / f'{problem}.tex').read_text(), system=system, effort=effort)
        g['answer'] = record['answer']
    out.write_text(json.dumps(g, indent=1) + '\n')
    return g


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('output', type=Path)
    parser.add_argument('--version', default='v1')
    parser.add_argument('--effort', default='high')
    parser.add_argument('--system-file', type=Path)
    args = parser.parse_args()
    system = args.system_file.read_text() if args.system_file else judge.SYSTEM
    judge.PROMPT_VERSION = args.version
    cache = args.output.parent / f'grades-{args.version}'
    cache.mkdir(exist_ok=True)
    with ThreadPoolExecutor(10) as pool:
        grades = list(pool.map(lambda p: grade(args.output, cache, p, args.effort, system), PROBLEMS))
    human = json.loads((EVAL / 'human_scores.json').read_text())
    systems = sorted({k.split('/')[1] for k in human})
    lines = ['| Problem | Our answer | Judge correctness | ' + ' | '.join(systems) + ' |',
             '|---|---|---|' + '---|' * len(systems)]
    for p, g in zip(PROBLEMS, grades):
        cells = [f'{human[f"{p}/{s}"]["correctness"]:+.2f}' if human.get(f'{p}/{s}', {}).get('correctness') is not None
                 else '-' for s in systems]
        lines.append(f'| {p} | {g["answer"]} | {g["correctness"]:+.1f} | ' + ' | '.join(cells) + ' |')
    totals = [sum(human[f'{p}/{s}']['correctness'] for p in PROBLEMS
                  if human.get(f'{p}/{s}', {}).get('correctness') is not None) / 10 for s in systems]
    lines.append(f'| Avg over 10 | | {sum(g["correctness"] for g in grades) / 10:+.2f} | '
                 + ' | '.join(f'{t:+.2f}' for t in totals) + ' |')
    table = '\n'.join(lines) + '\n'
    (args.output.parent / f'grades-{args.version}.md').write_text(table)
    print(table)


if __name__ == '__main__':
    main()
