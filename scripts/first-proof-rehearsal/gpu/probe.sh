#!/bin/bash
# Probe the local SGLang server: a plain chat with integer reasoning_effort, the same via
# chat_template_kwargs, and a tool call. Prints sizes, not the key.
K=$(cat /root/sgl/key); U=http://127.0.0.1:30000/v1
H=(-H "Authorization: Bearer $K" -H 'Content-Type: application/json')
echo "no-key: $(curl -s -o /dev/null -w '%{http_code}' $U/models)"
curl -s "${H[@]}" $U/models | python3 -c "import json,sys;print([m['id'] for m in json.load(sys.stdin)['data']])"
q='{"role":"user","content":"Is 2^61-1 prime? Answer yes or no, then one sentence."}'
for body in \
  "{\"model\":\"deepseek-flash\",\"max_tokens\":4000,\"reasoning_effort\":1,\"messages\":[$q]}" \
  "{\"model\":\"deepseek-flash\",\"max_tokens\":4000,\"reasoning_effort\":100,\"messages\":[$q]}" \
  "{\"model\":\"deepseek-flash\",\"max_tokens\":4000,\"chat_template_kwargs\":{\"reasoning_effort\":100},\"messages\":[$q]}" \
  "{\"model\":\"deepseek-flash\",\"max_tokens\":4000,\"reasoning_effort\":\"high\",\"messages\":[$q]}"; do
  s=$(date +%s.%N)
  curl -s "${H[@]}" $U/chat/completions -d "$body" | python3 -c "
import json,sys
r=json.load(sys.stdin)
if 'choices' not in r: print('ERR',str(r)[:300]); sys.exit()
m=r['choices'][0]['message']; u=r.get('usage',{})
print('reasoning_chars',len(m.get('reasoning_content') or ''),'content',repr((m.get('content') or '')[:80]),'completion_tokens',u.get('completion_tokens'))"
  echo "  $(python3 -c "import time;print(round(time.time()-$s,1))")s"
done
curl -s "${H[@]}" $U/chat/completions -d '{"model":"deepseek-flash","max_tokens":4000,"reasoning_effort":20,"messages":[{"role":"user","content":"Read the file /etc/hostname using the tool."}],"tools":[{"type":"function","function":{"name":"read_file","description":"Read a file","parameters":{"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}}}]}' | python3 -c "
import json,sys
r=json.load(sys.stdin); m=r['choices'][0]['message']
print('finish',r['choices'][0]['finish_reason'],'tool_calls',json.dumps(m.get('tool_calls'))[:300])"
ss -ltnp | grep ':30000'
# Responses API (Debargha's swarm branch speaks it to deepseek-flash)
curl -s "${H[@]}" $U/responses -d '{"model":"deepseek-flash","max_output_tokens":2000,"input":"Say hi in one word."}' | python3 -c "
import json,sys
t=sys.stdin.read()
try:
  r=json.loads(t); print('responses:', r.get('status'), [o.get('type') for o in r.get('output',[])], str(r.get('error'))[:200])
except Exception: print('responses raw:', t[:300])"
