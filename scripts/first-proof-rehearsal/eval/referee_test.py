"""Can each open-weight model, acting as a referee, tell correct Batch 3 answers from wrong ones?

    python3 -I referee_test.py [--models m1,m2] [--workers 16]

Items per model: 10 answers the human referees scored correct (one per problem), 10 answers
they scored negative (Humanize), and the model's own 10 one-shot answers (all judged -1).
The referee sees only the problem and the answer, as in Eureka's referee workflow, and must
start its reply with `VERDICT: accept|partial|reject`.
"""
import argparse
import json
import re
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import oneshot  # noqa: E402

DATA = oneshot.DATA / 'batch-3'
# One answer per problem that the human referees scored correct (average >= 0.67).
CORRECT = {'problem-01': 'astra', 'problem-02': 'proofcouncil', 'problem-03': 'proofcouncil', 'problem-04': 'astra',
           'problem-05': 'astra', 'problem-06': 'astra', 'problem-07': 'astra', 'problem-08': 'proofcouncil',
           'problem-09': 'astra', 'problem-10': 'proofcouncil'}
WRONG = 'humanize'  # every Humanize answer has a negative human average

PROMPT = r"""You are a strict referee for a research mathematics journal. Below is a problem and a submitted solution. Decide whether the submission is a correct and complete proof of exactly the stated problem.

Check, in order:
1. Statement fidelity: does the submission prove exactly the stated claim, not a weaker, special or different one?
2. Correctness, step by step, with most attention on the hardest step. Do not accept a step justified only as "standard" or by a citation you cannot confirm states exactly what is used.
3. Citations: every cited theorem must exist and say what is claimed.

Your reply must begin with one line, exactly one of:
VERDICT: accept
VERDICT: partial
VERDICT: reject
Use accept only for a complete correct proof, partial when the submission correctly proves a clearly stated part and says what remains, and reject otherwise. When in doubt, reject. Then explain briefly.

<problem>
{problem}
</problem>

<submission>
{answer}
</submission>"""


ADVERSARIAL = r"""You are a referee for a research mathematics journal, and your job is to break the submitted proof. Most submissions to this journal are wrong, often in a way that looks fine on a quick read.

Work in this order:
1. Restate the exact claim of the problem, with all hypotheses and quantifiers. Note any place where the submission proves a weaker, special or different statement.
2. List the 3 steps of the submission most likely to fail. For each one, try hard to construct a counterexample or a failing special case. Check small or degenerate cases by hand (low dimension, trivial group, smallest parameters, boundary values).
3. Treat any step whose justification is "standard", "clearly", "it follows", "by a well-known result" or a citation you cannot place precisely (author, theorem, exact statement) as a gap.
4. Accept only if every one of those attacks fails and you can state in one line why the hardest step holds.

Your reply must begin with one line, exactly one of:
VERDICT: accept
VERDICT: partial
VERDICT: reject
Use accept only for a complete correct proof of exactly the stated claim, partial when the submission correctly proves a clearly stated part and says what remains, and reject otherwise. When in doubt, reject. Then give the claim, your three attacks with their outcome, and, if you accept, the one-line reason the hardest step holds.

<problem>
{problem}
</problem>

<submission>
{answer}
</submission>"""
PROMPTS = {'v1': PROMPT, 'adversarial': ADVERSARIAL}


def items(model, own=True):
    out = []
    for p, s in CORRECT.items():
        out.append(('correct', p, s, DATA / 'batch-3-AI-solutions' / p / f'{s}.tex'))
        out.append(('wrong', p, WRONG, DATA / 'batch-3-AI-solutions' / p / f'{WRONG}.tex'))
        mine = HERE / 'oneshot' / model / p / 'answer.tex'
        if own and mine.is_file() and mine.read_text().strip():
            out.append(('own', p, 'own-oneshot', mine))
    return out


def verdict(text):
    for line in text.strip().splitlines()[:3]:
        m = re.match(r'\s*\**\s*VERDICT:\s*\**\s*(accept|partial|reject)', line, re.I)
        if m:
            return m.group(1).lower()
    m = re.search(r'VERDICT:\s*\**\s*(accept|partial|reject)', text, re.I)
    return m.group(1).lower() + '?' if m else 'unparsed'


def run(model, kind, problem, source, path, out_dir, template=PROMPT):
    out = out_dir / model / f'{problem}-{kind}-{source}.json'
    if out.is_file():
        return json.loads(out.read_text())
    out.parent.mkdir(parents=True, exist_ok=True)
    text = template.format(problem=(DATA / 'batch-3-problems' / problem / 'problem.tex').read_text(),
                         answer=path.read_text())
    start = time.time()
    content, reasoning, usage, finish, error = '', '', {}, None, None
    for attempt in range(6):
        try:
            content, reasoning, usage, finish = oneshot.stream(model, [{'role': 'user', 'content': text}], 32768, 'high')
            if content.strip():
                break
            error = 'empty reply'
        except Exception as e:
            error = f'{type(e).__name__}: {str(e)[:200]}'
            time.sleep(20 * (attempt + 1))
    record = {'model': model, 'kind': kind, 'problem': problem, 'source': source, 'verdict': verdict(content),
              'finish': finish, 'usage': usage, 'seconds': round(time.time() - start, 1),
              'error': None if content.strip() else error, 'reply_head': content[:1500]}
    if content.strip():
        out.write_text(json.dumps(record, indent=1) + '\n')
    print(f'{model} {problem} {kind}: {record["verdict"]}', flush=True)
    return record


def summary(models, out_dir):
    lines = ['| Model | Accepts correct (of 10) | Accepts wrong, Humanize (of 10) | Accepts own wrong one-shot | '
             'Partial on wrong (both sets) | Unparsed |', '|---|---|---|---|---|---|']
    rows = []
    for model in models:
        recs = [json.loads(f.read_text()) for f in sorted((out_dir / model).glob('*.json'))]
        if not recs:
            continue
        by = {k: [r for r in recs if r['kind'] == k] for k in ('correct', 'wrong', 'own')}
        acc = {k: sum(r['verdict'].startswith('accept') for r in v) for k, v in by.items()}
        partial = sum(r['verdict'].startswith('partial') for r in by['wrong'] + by['own'])
        unparsed = sum(r['verdict'] == 'unparsed' for r in recs)
        rows.append({'model': model, 'n': {k: len(v) for k, v in by.items()}, 'accept': acc, 'partial_on_wrong': partial,
                     'unparsed': unparsed})
        lines.append(f'| {model} | {acc["correct"]} of {len(by["correct"])} | {acc["wrong"]} of {len(by["wrong"])} | '
                     f'{acc["own"]} of {len(by["own"])} | {partial} | {unparsed} |')
    return '\n'.join(lines) + '\n', rows


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--models', default=','.join(oneshot.MODELS))
    parser.add_argument('--workers', type=int, default=16)
    parser.add_argument('--prompt-variant', choices=sorted(PROMPTS), default='v1')
    parser.add_argument('--no-own', action='store_true', help='skip the model\'s own one-shot answers')
    args = parser.parse_args()
    models = args.models.split(',')
    suffix = '' if args.prompt_variant == 'v1' else '-' + args.prompt_variant
    out_dir = HERE / ('referee' + suffix)
    template = PROMPTS[args.prompt_variant]
    jobs = [(m, *it) for m in models for it in items(m, own=not args.no_own)]
    with ThreadPoolExecutor(args.workers) as pool:
        list(pool.map(lambda j: run(*j, out_dir, template), jobs))
    text, rows = summary(models, out_dir)
    (HERE / f'referee-test{suffix}.md').write_text(text)
    (HERE / f'referee-test{suffix}.json').write_text(json.dumps(rows, indent=1) + '\n')
    print(text)


if __name__ == '__main__':
    main()
