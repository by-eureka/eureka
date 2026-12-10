#!/usr/bin/env python3
"""A scripted harness for scripts/first-proof.py tests.

The problem's `% fixture:` line holds JSON. `research` lists one entry per lead:
null for a lead without a candidate, or {"status", "writeup"}. A write-up's
`% referees:` line lists one verdict per referee, `failed` for a failed referee
or `missing` for a referee that left no receipt. `sleep` makes the run wait for
SIGTERM, and `stubborn` makes it ignore SIGTERM.
"""
import json
from pathlib import Path
import signal
import sys
import time

argv = sys.argv[1:]
option = lambda name: argv[argv.index(name) + 1]
template, store, workflow = Path(option('--template')), Path(option('--store')), option('--workflow')
(store.parent / 'argv.json').write_text(json.dumps(argv))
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
    for number, lead in enumerate(fixture['research'], 1):
        if lead is None:
            receipt(number, {'status': 'failed', 'candidate': None})
            continue
        attempt = receipt(number, {'status': lead['status'], 'candidate': None})
        candidate = attempt / 'candidate'
        candidate.mkdir()
        (candidate / 'Writeup.tex').write_text(lead['writeup'])
        (attempt / 'result.json').write_text(json.dumps({'status': lead['status'], 'candidate': str(candidate)}))
else:
    writeup = (template / 'Writeup.tex').read_text()
    verdicts = writeup.split('% referees:', 1)[1].split('\n', 1)[0].split()
    for number, verdict in enumerate(verdicts, 1):
        if verdict == 'failed':
            receipt(number, {'status': 'failed', 'note': None})
        elif verdict != 'missing':
            receipt(number, {'status': 'reported', 'note': f'VERDICT: {verdict}\nfixture report'})
sys.exit(fixture.get('exit', 0))
