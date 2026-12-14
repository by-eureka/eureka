#!/usr/bin/env python3
"""A scripted harness for scripts/first-proof.py tests.

The problem's `% fixture:` line holds JSON. `research` lists one entry per lead:
null for a lead without a candidate, or {"status", "writeup"}. `revisions` lists
the leads of later rounds, which the driver runs from `round-N` directories.
A research run traces one model response per lead, with its reasoning saved
when the lead has a candidate. A write-up's `% referees:` line lists one verdict
per referee, `failed` for a failed referee or `missing` for a referee that left
no receipt. A `% panel:` line of `model=verdict` pairs gives each referee model
its own verdict instead. `sleep` makes the run wait for SIGTERM, and `stubborn` makes it
ignore SIGTERM. `exit` sets the exit code. Each run saves the API key it got.
"""
import json
import os
from pathlib import Path
import re
import signal
import sys
import time

argv = sys.argv[1:]
option = lambda name: argv[argv.index(name) + 1]
template, store, workflow = Path(option('--template')), Path(option('--store')), option('--workflow')
(store.parent / 'argv.json').write_text(json.dumps(argv))
(store.parent / 'key').write_text(os.environ.get('DEEPSEEK_API_KEY', ''))
problem = (template / 'Problem.tex').read_text()
fixture = json.loads(problem.split('% fixture:', 1)[1].split('\n', 1)[0])
attempts = store / 'pool-fixture' / 'attempts'
if workflow in fixture.get('sleep', []):
    if fixture.get('stubborn'):
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
    else:
        signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    time.sleep(60)


def receipt(number, result):
    attempt = attempts / f'attempt-{number:06d}'
    attempt.mkdir(parents=True)
    (attempt / 'result.json').write_text(json.dumps(result))
    return attempt


if workflow == 'research':
    found = re.search(r'round-(\d+)', str(template))
    round_ = int(found.group(1)) if found else 1
    leads = fixture['research'] if round_ == 1 else fixture['revisions'][round_ - 2]
    events = [{'ts_ms': 1, 'attempt': 'controller', 'event': 'run_start'}]
    for number, lead in enumerate(leads, 1):
        attempt = receipt(number, {'status': 'failed' if lead is None else lead['status'], 'candidate': None})
        response = attempt / 'response-0001.json'
        events.append({'ts_ms': 1000 + number, 'attempt': attempt.name, 'event': 'model', 'request_number': 1,
                       'response': str(response), 'ms': 5,
                       'usage': {'input_tokens': 100, 'cached_input_tokens': 10, 'output_tokens': 20,
                                 'reasoning_tokens': 0}})
        if lead is None:
            continue
        response.write_text(json.dumps({'items': [
            {'type': 'reasoning', 'content': [{'type': 'reasoning_text', 'text': 'Try n=2.'}]},
            {'type': 'reasoning'}, {'type': 'message', 'content': []}],
            'response': {'provider_usage': {'prompt_tokens': 100, 'completion_tokens': 20}}}))
        candidate = attempt / 'candidate'
        candidate.mkdir()
        (candidate / 'Writeup.tex').write_text(lead['writeup'])
        (attempt / 'result.json').write_text(json.dumps({'status': lead['status'], 'candidate': str(candidate)}))
    events.append({'ts_ms': 2000, 'attempt': 'controller', 'event': 'model', 'usage': {}})
    Path(option('--trace')).write_text(''.join(json.dumps(event) + '\n' for event in events))
else:
    writeup = (template / 'Writeup.tex').read_text()
    if '% panel:' in writeup:
        panel = dict(pair.split('=') for pair in writeup.split('% panel:', 1)[1].split('\n', 1)[0].split())
        verdicts = [panel[option('--model')]]
    else:
        verdicts = writeup.split('% referees:', 1)[1].split('\n', 1)[0].split()
    for number, verdict in enumerate(verdicts, 1):
        if verdict == 'failed':
            receipt(number, {'status': 'failed', 'note': None})
        elif verdict != 'missing':
            receipt(number, {'status': 'reported', 'note': f'VERDICT: {verdict}\nfixture report {number}'})
sys.exit(fixture.get('exit', 0))
