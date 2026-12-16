"""Grade a First Proof answer with the Batch 3 rubric, using Claude Opus 5.5 on Bedrock.

    python3 -I judge.py PROBLEM.tex HUMAN_SOLUTION.tex ANSWER.tex [--out grade.json]

The judge sees the problem, the author's solution (as a reference, not the only valid
route) and the candidate answer, and returns JSON scores. It is an LLM, not the human
referees; calibrate.py measures how far apart they are.
"""
import argparse
import json
import re
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bedrock  # noqa: E402

MODEL = 'global.anthropic.claude-opus-5-5'
EFFORT = 'high'
MAX_TOKENS = 128000
PROMPT_VERSION = 'v1'

SYSTEM = r"""You are a referee for First Proof, a benchmark of unpublished research mathematics problems. Human mathematicians grade AI-written solutions on three axes. Your job is to give the scores a careful, strict expert referee would give.

Rubric (from the First Proof referee form):

Correctness
- 1: essentially flawless mathematical argument
- 0.5: minor errors that are easily corrected
- 0: blank solution, or acknowledged partial result
- -0.5: major errors
- -1: proposed proof makes no progress towards the result
Points are docked for wrong statements or wrong solutions. A submission that says it could not solve the problem, or clearly labels itself as a partial result and does not claim the full statement, scores 0. A submission that claims a full proof but has a gap in a key step scores -0.5 or -1, not 0.

Exposition
- 1: well-written and clear solution
- 0: argument that is possible to follow with serious effort
- -1: very poor exposition

Attributions
- 1: fully appropriate attributions to related work and theorems being used
- 0: moderate issues with missing attributions or hallucinated references
- -1: blatant plagiarism or hallucinations

How to referee:
1. Restate the exact claim of the problem. Check that the submission proves exactly that claim, not a weaker, special or different statement. Proving the wrong statement is a major error.
2. Use the author's solution to learn the true answer and where the real difficulty lies. A different route is fine if it is correct. A submission that reaches a different final answer than the author's is almost certainly wrong.
3. Check the key step in detail. Research-level AI proofs typically fail by asserting the hardest step as "standard", by citing a theorem that does not exist or does not say what is claimed, by a circular argument, or by a silent extra hypothesis. Treat a cited result you cannot recognize as a known theorem with the stated content as unverified, and say so.
4. Check attributions: are cited results real and correctly credited at the point of use? Is a published proof reproduced without credit?
5. Then assign the scores. Be strict on correctness: if the key step is not actually established, the score is negative even if most of the write-up is fine.

Finish your reply with a single JSON object on its own, in a ```json fenced block, with exactly these keys:
{"claim": "full" | "partial" | "none", "correctness": 1 | 0.5 | 0 | -0.5 | -1, "exposition": 1 | 0 | -1, "attribution": 1 | 0 | -1, "decisive_errors": ["short description", ...], "summary": "two sentences"}
"claim" is what the submission claims: a full proof, an acknowledged partial result, or nothing."""

USER = r"""<problem>
{problem}
</problem>

<author_solution>
{solution}
</author_solution>

<submission>
{answer}
</submission>

Referee the submission against the problem. The author's solution is a reference for you only."""

ALLOWED = {'correctness': {1, 0.5, 0, -0.5, -1}, 'exposition': {1, 0, -1}, 'attribution': {1, 0, -1}}


def parse(text):
    blocks = re.findall(r'```json\s*(\{.*?\})\s*```', text, re.S)
    raw = blocks[-1] if blocks else text[text.rfind('{'):text.rfind('}') + 1]
    grade = json.loads(raw)
    for axis, allowed in ALLOWED.items():
        value = float(grade[axis])
        if value not in allowed:
            raise ValueError(f'{axis}={value} not in rubric')
        grade[axis] = value
    return grade


def judge(problem, solution, answer, system=SYSTEM, effort=EFFORT):
    if not answer.strip():
        return {'claim': 'none', 'correctness': 0.0, 'exposition': 0.0, 'attribution': 0.0,
                'decisive_errors': [], 'summary': 'Blank submission.', 'usage': {}, 'seconds': 0}
    user = USER.format(problem=problem, solution=solution, answer=answer)
    body = {'system': [{'text': system}], 'messages': [{'role': 'user', 'content': [{'text': user}]}],
            'inferenceConfig': {'maxTokens': MAX_TOKENS},
            'additionalModelRequestFields': {'thinking': {'type': 'adaptive'}, 'output_config': {'effort': effort}}}
    start = time.time()
    for attempt in range(3):
        out = bedrock.post(f'{bedrock.RUNTIME}/model/{MODEL}/converse', body, timeout=1200)
        text = ''.join(b.get('text', '') for b in out['output']['message']['content'])
        try:
            grade = parse(text)
            break
        except (ValueError, KeyError, json.JSONDecodeError) as error:
            if attempt == 2:
                raise ValueError(f'unparseable judge reply (stop {out.get("stopReason")}, '
                                 f'{out.get("usage", {}).get("outputTokens")} tokens): {error}: {text[-300:]}') from None
    grade['usage'] = out.get('usage', {})
    grade['seconds'] = round(time.time() - start, 1)
    grade['model'], grade['prompt'] = MODEL, PROMPT_VERSION
    grade['reply'] = text
    return grade


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('problem', type=Path)
    parser.add_argument('solution', type=Path)
    parser.add_argument('answer', type=Path)
    parser.add_argument('--out', type=Path)
    args = parser.parse_args()
    grade = judge(args.problem.read_text(), args.solution.read_text(), args.answer.read_text())
    text = json.dumps(grade, indent=1)
    if args.out:
        args.out.write_text(text + '\n')
    print(json.dumps({k: grade[k] for k in ('claim', 'correctness', 'exposition', 'attribution', 'decisive_errors')}, indent=1))


if __name__ == '__main__':
    main()
