"""Can the strong Bedrock models (via Converse) referee better than the open-model panel?

    python3 -I strong_referee.py [--models m1,m2] [--workers 20]

Items: every Batch 3 AI answer with a human score (correct = human average >= 0.67,
wrong = < 0, mid otherwise), plus the 9 answers rehearsal r2 submitted and the full proofs of the
strong one-shots, labelled by the calibrated judge. The referee sees only the
problem and the answer, with the adversarial prompt of referee_test.py.
"""
import argparse
import json
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from itertools import combinations
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import bedrock  # noqa: E402
import oneshot  # noqa: E402
from referee_test import ADVERSARIAL, verdict  # noqa: E402

DATA = oneshot.DATA / 'batch-3'
R2 = Path.home() / 'work/collab/dryrun/results/batch3-r2/scored'
OUT = HERE / 'strong-referee'
ONESHOT = ['global.openai.gpt-6.2-astra', 'global.openai.gpt-6.2-sol', 'global.xai.grok-4.7']
MODELS = ['global.openai.gpt-6.2-astra', 'global.openai.gpt-6.2-sol', 'global.xai.grok-4.7',
          'global.anthropic.claude-opus-5-5']


def extra(model):
    if '.openai.' in model:
        return {'reasoning': {'effort': 'high'}}
    if '.anthropic.' in model:
        return {'thinking': {'type': 'adaptive'}}
    return None


def items():
    human = json.loads((HERE / 'human_scores.json').read_text())
    out = []
    for key, v in sorted(human.items()):
        s = v.get('correctness')
        if s is None:
            continue
        problem, system = key.split('/')
        kind = 'correct' if s >= 0.67 else 'wrong' if s < 0 else 'mid'
        out.append((kind, problem, system, s, DATA / 'batch-3-AI-solutions' / problem / f'{system}.tex'))
    # Full proofs from the strong one-shots: subtle errors, and each model's own answers.
    for model in ONESHOT:
        for g in sorted((HERE / 'oneshot' / model).glob('problem-*/grade-v1.json')):
            grade = json.loads(g.read_text())
            if grade['claim'] == 'full' and (grade['correctness'] >= 0.5 or grade['correctness'] < 0):
                kind = 'os-correct' if grade['correctness'] >= 0.5 else 'os-wrong'
                out.append((kind, g.parent.name, model.split('.')[-1], grade['correctness'], g.parent / 'answer.tex'))
    for g in sorted((R2 / 'grades-v1').glob('*.json')):
        grade = json.loads(g.read_text())
        if grade['answer'] in ('proved', 'partial'):
            kind = f'r2-{grade["answer"]}'
            out.append((kind, g.stem, 'r2', grade['correctness'], R2 / 'output' / f'{g.stem}.tex'))
    return out


def run(model, kind, problem, source, score, path):
    out = OUT / model / f'{problem}-{source}.json'
    if out.is_file():
        return json.loads(out.read_text())
    out.parent.mkdir(parents=True, exist_ok=True)
    text = ADVERSARIAL.format(problem=(DATA / 'batch-3-problems' / problem / 'problem.tex').read_text(),
                              answer=path.read_text())
    body = {'messages': [{'role': 'user', 'content': [{'text': text}]}], 'inferenceConfig': {'maxTokens': 64000}}
    if extra(model):
        body['additionalModelRequestFields'] = extra(model)
    start, error, content, usage = time.time(), None, '', {}
    for attempt in range(4):
        try:
            reply = bedrock.post(f'{bedrock.RUNTIME}/model/{model}/converse', body, timeout=3600)
            content = ''.join(b.get('text', '') for b in reply['output']['message']['content'])
            usage = reply.get('usage', {})
            if content.strip():
                break
            error = 'empty reply'
        except Exception as e:
            error = f'{type(e).__name__}: {str(e)[:300]}'
            time.sleep(30 * (attempt + 1))
    record = {'model': model, 'kind': kind, 'problem': problem, 'source': source, 'score': score,
              'verdict': verdict(content), 'seconds': round(time.time() - start, 1),
              'usage': {k: usage.get(k) for k in ('inputTokens', 'outputTokens')},
              'error': None if content.strip() else error, 'reply': content}
    if content.strip():
        out.write_text(json.dumps(record, indent=1) + '\n')
    print(f'{model.split(".")[-1]} {problem} {source} {kind}: {record["verdict"]} ({record["seconds"]}s)', flush=True)
    return record


def load(models):
    recs = {}
    for m in models:
        for f in (OUT / m).glob('*.json'):
            r = json.loads(f.read_text())
            recs[(m, r['problem'], r['source'])] = r
    return recs


def summary(models):
    recs = load(models)
    keys = sorted({(r['kind'], r['problem'], r['source']) for r in recs.values()})
    kinds = ['correct', 'mid', 'wrong', 'r2-proved', 'os-correct', 'os-wrong']
    count = {k: sum(1 for x in keys if x[0] == k) for k in kinds}
    lines = ['| Referee | ' + ' | '.join(f'accepts {k} (of {count[k]})' for k in kinds) + ' | partial on wrong + r2-proved |',
             '|---|' + '---|' * (len(kinds) + 1)]

    def row(name, members):
        acc, part = {k: 0 for k in kinds}, 0
        for kind, problem, source in keys:
            vs = [recs.get((m, problem, source), {}).get('verdict', 'missing') for m in members]
            if all(v.startswith('accept') for v in vs):
                acc[kind] += 1
            elif kind in ('wrong', 'r2-proved', 'os-wrong') and all(v.startswith(('accept', 'partial')) for v in vs):
                part += 1
        lines.append(f'| {name} | ' + ' | '.join(str(acc[k]) for k in kinds) + f' | {part} |')

    for m in models:
        row(m.split('.', 1)[1], [m])
    for n in (2, 3):
        for combo in combinations(models, n):
            row(' + '.join(m.split('.')[-1] for m in combo), combo)
    return '\n'.join(lines) + '\n'


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--models', default=','.join(MODELS))
    parser.add_argument('--workers', type=int, default=20)
    args = parser.parse_args()
    models = args.models.split(',')
    jobs = [(m, *it) for it in items() for m in models]
    with ThreadPoolExecutor(args.workers) as pool:
        list(pool.map(lambda j: run(*j), jobs))
    text = summary(models)
    (HERE / 'strong-referee.md').write_text(text)
    print(text)


if __name__ == '__main__':
    main()
