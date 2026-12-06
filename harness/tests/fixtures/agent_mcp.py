"""A local MCP peer for controller tests. It advertises no Lean tools."""
import json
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
    else:
        raise ValueError('Unexpected MCP request: ' + request['method'])
    print(json.dumps({'jsonrpc': '2.0', 'id': request['id'], 'result': result}), flush=True)
