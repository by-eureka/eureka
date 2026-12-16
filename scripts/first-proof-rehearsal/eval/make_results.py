"""Write RESULTS.md from the calibration and baseline outputs.

    python3 -I make_results.py --judge v1 [--recommend "text"]
"""
import argparse
import json
from pathlib import Path

HERE = Path(__file__).resolve().parent


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--judge', default='v1')
    parser.add_argument('--recommend', default='')
    parser.add_argument('--notes', default='')
    args = parser.parse_args()
    calib = (HERE / f'calibration-{args.judge}.md').read_text()
    calib_head = calib.split('| Answer |')[0].rstrip()
    base = (HERE / f'baselines-{args.judge}.md').read_text()
    parts = [
        '# Batch 3 dry-run eval: judge calibration and one-shot baselines',
        '',
        f'Judge: Claude Opus 5.5 on Bedrock (adaptive thinking), prompt {args.judge} in judge.py, with the problem, '
        'the author\'s solution and the answer. One-shot: First Proof\'s official prompt '
        '(openai-system-c-prompt.txt), Bedrock chat completions, reasoning_effort high, one call per '
        'problem. Caveat: the judge is an LLM that reads the author\'s solution, not the human referees. It tracks '
        'them closely on Batch 3 (below), but a 0.5 vs 1 call is within its error, and Batch 4 referees will not '
        'have a judge like this.',
        '',
        '## Judge calibration against the Batch 3 human referees',
        '',
        calib_head,
        '',
        f'Per-answer detail: calibration-{args.judge}.md.',
        '',
        '## One-shot baselines (official prompt, Batch 3, judged)',
        '',
        base.rstrip(),
        '',
        'Avg correctness is over all 10 problems (a missing answer would count 0). Truncated = stopped at the '
        'token limit. Completion tokens include reasoning (the chat API does not split them out).',
    ]
    ref = HERE / 'referee-test.md'
    if ref.is_file():
        parts += ['', '## Referee test (can the model reject wrong answers?)', '',
                  'Each model, as a referee with only the problem and the answer, on 10 answers the human referees '
                  'scored correct (Astra or ProofCouncil), the 10 Humanize answers (all scored negative by humans) and '
                  'its own 10 one-shot answers (all judged -1). Prompt v1 in referee_test.py.', '', ref.read_text().rstrip()]
    pan = HERE / 'panels.json'
    if pan.is_file():
        rows = json.loads(pan.read_text())
        three = {'moonshotai.kimi-k2-thinking', 'moonshotai.kimi-k2.5', 'zai.glm-5'}
        pick = {}
        for r in rows:
            if set(r['panel'].split(' + ')) <= three:
                pick.setdefault(r['panel'], {})[r['variant']] = (r['true'], r['false'])
        lines = ['| Panel (all must accept) | v1 true /10 | v1 false /10 | adversarial true /10 | adversarial false /10 |',
                 '|---|---|---|---|---|']
        for name in sorted(pick, key=lambda n: (n.count('+'), n)):
            v, a = pick[name].get('v1', ('-', '-')), pick[name].get('adversarial', ('-', '-'))
            lines.append(f'| {name} | {v[0]} | {v[1]} | {a[0]} | {a[1]} |')
        if (HERE / 'panels-3.txt').is_file():
            lines.append((HERE / 'panels-3.txt').read_text().rstrip())
        parts += ['', '## Adversarial referee prompt and panels', '',
                  'Same 10 correct and 10 Humanize-wrong answers. The adversarial prompt asks the referee to restate '
                  'the claim, attack the 3 weakest steps with counterexamples and small cases, treat "standard" or an '
                  'unplaceable citation as a gap, and accept only with a one-line reason the hardest step holds.', '',
                  '\n'.join(lines)]
    if args.notes:
        parts += ['', '## Notes', '', args.notes]
    if args.recommend:
        parts += ['', '## Recommendation', '', args.recommend]
    (HERE / 'RESULTS.md').write_text('\n'.join(parts) + '\n')
    print((HERE / 'RESULTS.md').read_text())


if __name__ == '__main__':
    main()
