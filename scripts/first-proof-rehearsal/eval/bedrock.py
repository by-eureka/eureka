"""Bedrock calls over HTTPS with the account's bearer key (never logged)."""
import json
import os
import random
import time
import urllib.error
import urllib.request
from pathlib import Path

REGION = 'us-west-2'
RUNTIME = f'https://bedrock-runtime.{REGION}.amazonaws.com'
# CHAT_BASE_URL and CHAT_API_KEY_FILE point the chat calls at another OpenAI-compatible
# server (e.g. a self-hosted SGLang on 127.0.0.1); CHAT_EXTRA_BODY (JSON) is merged into each body.
CHAT_BASE = os.environ.get('CHAT_BASE_URL', '')  # OpenAI-compatible chat completions endpoint
EXTRA_BODY = json.loads(os.environ.get('CHAT_EXTRA_BODY', '{}'))
RETRY_CODES = {429, 500, 502, 503, 504}


def _key():
    path = os.environ.get('CHAT_API_KEY_FILE')
    return Path(path).read_text().strip() if path else os.environ['AWS_BEARER_TOKEN_BEDROCK']


def _headers():
    return {'Authorization': 'Bearer ' + _key(), 'Content-Type': 'application/json'}


class BedrockError(Exception):
    def __init__(self, code, body):
        super().__init__(f'HTTP {code}: {body[:500]}')
        self.code, self.body = code, body


def post(url, body, timeout=3600, tries=8, stream=False):
    """POST JSON with backoff on throttling and server errors. Returns the response object or parsed JSON."""
    data = json.dumps(body).encode()
    for attempt in range(tries):
        req = urllib.request.Request(url, data, _headers())
        try:
            resp = urllib.request.urlopen(req, timeout=timeout)
            return resp if stream else json.loads(resp.read())
        except urllib.error.HTTPError as e:
            text = e.read().decode(errors='replace')
            if e.code in RETRY_CODES and attempt + 1 < tries:
                time.sleep(min(300, 5 * 2 ** attempt) * (0.5 + random.random()))
                continue
            raise BedrockError(e.code, text) from None
        except (urllib.error.URLError, TimeoutError, ConnectionError) as e:
            if attempt + 1 < tries:
                time.sleep(min(300, 5 * 2 ** attempt) * (0.5 + random.random()))
                continue
            raise BedrockError(0, f'{type(e).__name__}: {e}') from None


def converse(model, system, user, max_tokens=32000, thinking_budget=16000, timeout=3600):
    """Claude via Converse. Returns (text, usage, thinking_used)."""
    body = {'system': [{'text': system}], 'messages': [{'role': 'user', 'content': [{'text': user}]}],
            'inferenceConfig': {'maxTokens': max_tokens}}
    variants = []
    if thinking_budget:
        variants.append({'thinking': {'type': 'adaptive'}})
        variants.append({'thinking': {'type': 'enabled', 'budget_tokens': thinking_budget}})
    variants.append(None)
    last = None
    for extra in variants:
        b = dict(body)
        if extra:
            b['additionalModelRequestFields'] = extra
        try:
            out = post(f'{RUNTIME}/model/{model}/converse', b, timeout=timeout)
        except BedrockError as e:
            if e.code == 400:
                last = e
                continue
            raise
        blocks = out['output']['message']['content']
        text = ''.join(b.get('text', '') for b in blocks)
        thought = any('reasoningContent' in b for b in blocks)
        return text, out.get('usage', {}), (extra or {}).get('thinking', {}).get('type') if thought or extra else None
    raise last
