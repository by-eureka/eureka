"""Run First Proof's official one-shot prompt on Batch 3 with open-weight Bedrock models.

    python3 -I oneshot.py [--models m1,m2] [--workers 16]

Each answer is saved under oneshot/<model>/problem-NN/ as answer.tex (LaTeX), raw.md (the
whole reply), reasoning.txt and meta.json. tokens.jsonl logs every call. Reruns skip answers
that are already saved.
"""
import argparse
import json
import re
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import bedrock  # noqa: E402

DATA = Path.home() / 'work/collab/data'
PROMPT = (DATA / 'one-shot-prompt.txt').read_text()
MODELS = ['deepseek.v3.2', 'moonshotai.kimi-k2-thinking', 'moonshotai.kimi-k2.5', 'zai.glm-5',
          'qwen.qwen3-235b-a22b-2507', 'minimax.minimax-m2.5', 'openai.gpt-oss-120b']
START_MAX_TOKENS = 131072
MIN_MAX_TOKENS = 16384
LOCK = threading.Lock()


def prompt(problem_tex):
    body = PROMPT.split('\n', 1)[1].strip() if PROMPT.startswith('OpenAI prompt') else PROMPT.strip()
    return body.replace('[Question]', problem_tex.strip())


def extract_latex(text):
    """The reply should be a LaTeX document. Strip Markdown fences around it if present."""
    fenced = re.findall(r'```(?:latex|tex)?\s*\n(.*?)```', text, re.S)
    docs = [f for f in fenced if '\\begin{document}' in f]
    if docs:
        return max(docs, key=len).strip() + '\n'
    if '\\begin{document}' in text:
        start = text.find('\\documentclass')
        start = start if start >= 0 else text.find('\\begin{document}')
        end = text.rfind('\\end{document}')
        return text[start:end + len('\\end{document}') if end >= 0 else len(text)].strip() + '\n'
    return text.strip() + '\n'


CONVERSE = ('anthropic.', 'openai.', 'xai.')  # served only on bedrock-runtime Converse


def converse(model, messages, max_tokens, effort):
    """One reply via Converse, shaped like stream(): (content, reasoning, usage, finish)."""
    body = {'messages': [{'role': m['role'], 'content': [{'text': m['content']}]} for m in messages],
            'inferenceConfig': {'maxTokens': min(max_tokens, 128000)}}
    if effort and 'anthropic.' in model:
        body['additionalModelRequestFields'] = {'thinking': {'type': 'adaptive', 'display': 'summarized'},
                                                'output_config': {'effort': effort}}
    elif effort and 'openai.' in model:
        body['additionalModelRequestFields'] = {'reasoning': {'effort': effort}}
    out = bedrock.post(f'{bedrock.RUNTIME}/model/{model}/converse', body, timeout=3600, tries=10)
    blocks = out['output']['message']['content']
    content = ''.join(b.get('text', '') for b in blocks)
    reasoning = ''.join(b['reasoningContent'].get('reasoningText', {}).get('text', '')
                        for b in blocks if 'reasoningContent' in b)
    usage = {'prompt_tokens': out['usage'].get('inputTokens'), 'completion_tokens': out['usage'].get('outputTokens')}
    return content, reasoning, usage, 'length' if out.get('stopReason') == 'max_tokens' else out.get('stopReason')


def stream(model, messages, max_tokens, effort):
    if any(k in model for k in CONVERSE):
        return converse(model, messages, max_tokens, effort)
    body = {'model': model, 'stream': True, 'stream_options': {'include_usage': True}, 'max_tokens': max_tokens,
            'messages': messages}
    if effort:
        body['reasoning_effort'] = effort
    body.update(bedrock.EXTRA_BODY)
    resp = bedrock.post(bedrock.CHAT_BASE + '/chat/completions', body, timeout=600, tries=10, stream=True)
    content, reasoning, usage, finish = [], [], None, None
    for raw in resp:
        line = raw.decode(errors='replace').strip()
        if not line.startswith('data:'):
            continue
        data = line[5:].strip()
        if data == '[DONE]':
            break
        event = json.loads(data)
        if event.get('usage'):
            usage = event['usage']
        for choice in event.get('choices', []):
            delta = choice.get('delta', {})
            content.append(delta.get('content') or '')
            reasoning.append(delta.get('reasoning') or delta.get('reasoning_content') or '')
            finish = choice.get('finish_reason') or finish
    return ''.join(content), ''.join(reasoning), usage or {}, finish


def solve(model, problem, out_root, log):
    out = out_root / model / problem
    if (out / 'meta.json').is_file():
        return json.loads((out / 'meta.json').read_text())
    out.mkdir(parents=True, exist_ok=True)
    tex = (DATA / 'batch-3' / 'batch-3-problems' / problem / 'problem.tex').read_text()
    messages = [{'role': 'user', 'content': prompt(tex)}]
    max_tokens, effort, start, error = START_MAX_TOKENS, 'high', time.time(), None
    content, reasoning, usage, finish = '', '', {}, None
    for attempt in range(8):
        try:
            content, reasoning, usage, finish = stream(model, messages, max_tokens, effort)
            if not content.strip() and attempt < 3:
                error = 'empty reply'
                continue
            break
        except bedrock.BedrockError as e:
            error = str(e)
            if e.code == 400 and 'reasoning_effort' in e.body and effort:
                effort = None
                continue
            if e.code == 400 and max_tokens > MIN_MAX_TOKENS:
                max_tokens //= 2
                continue
            if e.code in (0, 429) or e.code >= 500:
                time.sleep(30 * (attempt + 1))
                continue
            break
        except Exception as e:  # A dropped stream: retry the whole call.
            error = f'{type(e).__name__}: {e}'
            time.sleep(30 * (attempt + 1))
    seconds = round(time.time() - start, 1)
    meta = {'model': model, 'problem': problem, 'max_tokens': max_tokens, 'reasoning_effort': effort,
            'finish_reason': finish, 'usage': usage, 'reasoning_chars': len(reasoning),
            'content_chars': len(content), 'seconds': seconds, 'last_error': error if not content else None}
    (out / 'raw.md').write_text(content)
    (out / 'reasoning.txt').write_text(reasoning)
    (out / 'answer.tex').write_text(extract_latex(content) if content.strip() else '')
    if content.strip():
        (out / 'meta.json').write_text(json.dumps(meta, indent=1) + '\n')
    with LOCK:
        with log.open('a') as f:
            f.write(json.dumps({**meta, 'time': time.strftime('%Y-%m-%dT%H:%M:%S')}) + '\n')
    print(f'{model} {problem}: {len(content)} chars, {usage.get("completion_tokens")} completion tokens, '
          f'finish={finish}, {seconds}s{" ERROR " + str(error) if not content else ""}', flush=True)
    return meta


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--models', default=','.join(MODELS))
    parser.add_argument('--problems', default=','.join(f'problem-{n:02d}' for n in range(1, 11)))
    parser.add_argument('--workers', type=int, default=16)
    args = parser.parse_args()
    out_root = HERE / 'oneshot'
    out_root.mkdir(exist_ok=True)
    log = out_root / 'tokens.jsonl'
    jobs = [(m, p) for p in args.problems.split(',') for m in args.models.split(',')]
    with ThreadPoolExecutor(args.workers) as pool:
        list(pool.map(lambda job: solve(job[0], job[1], out_root, log), jobs))


if __name__ == '__main__':
    main()
