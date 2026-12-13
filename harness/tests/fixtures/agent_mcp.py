"""Local MCP peer for controller tests. Optional replies select by name and arguments."""
import json
from pathlib import Path
import sys

catalog = json.loads(Path(sys.argv[2]).read_text()) if len(sys.argv) > 2 else {}

for line in sys.stdin:
    request = json.loads(line)
    if 'id' not in request:
        continue
    if request['method'] == 'initialize':
        result = {'protocolVersion': request['params']['protocolVersion'], 'capabilities': {'tools': {}},
                  'serverInfo': {'name': 'controller-test', 'version': '1'}}
        if 'instructions' in catalog:
            result['instructions'] = catalog['instructions']
    elif request['method'] == 'tools/list':
        cursor = request.get('params', {}).get('cursor', '')
        result = catalog['pages'][cursor] if catalog else {'tools': []}
    elif request['method'] == 'tools/call':
        base = Path(sys.argv[1])
        params = request['params']
        with (base / 'mcp.jsonl').open('a') as log:
            print(json.dumps(params), file=log)
        reply = next((r for r in json.loads((base / 'replies.json').read_text())
                      if r['name'] == params['name'] and all(params['arguments'].get(k) == v
                      for k, v in r.get('match', {}).items())), None)
        if reply is None:
            result = {'isError': True, 'content': [{'type': 'text', 'text': 'unscripted tool call'}]}
        elif 'error' in reply:
            print(json.dumps({'jsonrpc': '2.0', 'id': request['id'], 'error': reply['error']}), flush=True)
            continue
        else:
            result = reply['reply']
    else:
        raise ValueError('Unexpected MCP request: ' + request['method'])
    print(json.dumps({'jsonrpc': '2.0', 'id': request['id'], 'result': result}), flush=True)
