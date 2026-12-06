"""Local MCP peer for controller tests. Optional replies select by name and arguments."""
import json
from pathlib import Path
import sys

for line in sys.stdin:
    request = json.loads(line)
    if 'id' not in request:
        continue
    if request['method'] == 'initialize':
        result = {'protocolVersion': request['params']['protocolVersion'], 'capabilities': {'tools': {}},
                  'serverInfo': {'name': 'controller-test', 'version': '1'}}
    elif request['method'] == 'tools/list':
        result = {'tools': []}
    elif request['method'] == 'tools/call':
        base = Path(sys.argv[1])
        params = request['params']
        with (base / 'mcp.jsonl').open('a') as log:
            print(json.dumps(params), file=log)
        result = next((r['reply'] for r in json.loads((base / 'replies.json').read_text())
                       if r['name'] == params['name'] and all(params['arguments'].get(k) == v
                       for k, v in r.get('match', {}).items())),
                      {'isError': True, 'content': [{'type': 'text', 'text': 'unscripted tool call'}]})
    else:
        raise ValueError('Unexpected MCP request: ' + request['method'])
    print(json.dumps({'jsonrpc': '2.0', 'id': request['id'], 'result': result}), flush=True)
