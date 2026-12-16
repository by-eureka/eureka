#!/bin/bash
# probe_model.sh MODEL: no-key, models, effort levels, tool call, responses. Prints sizes, never the key.
M=$1; K=$(cat /root/sgl/key); U=http://127.0.0.1:30000/v1
echo "no-key: $(curl -s -o /dev/null -w '%{http_code}' $U/models)"
q='{"role":"user","content":"Let S be the number of ordered pairs (a,b) of integers with 1<=a,b<=60 such that a^2+b^2 is divisible by 13. Find S. Give the number and one line of justification."}'
for extra in '"reasoning_effort":"low"' '"reasoning_effort":"high"' '"reasoning_effort":"max","temperature":1.0,"top_p":0.95'; do
  s=$(date +%s.%N)
  curl -s -H "Authorization: Bearer $K" -H 'Content-Type: application/json' $U/chat/completions -d "{\"model\":\"$M\",\"max_tokens\":60000,$extra,\"messages\":[$q]}" | python3 -c "
import json,sys
r=json.load(sys.stdin)
if 'choices' not in r: print('ERR',str(r)[:300]); sys.exit()
m=r['choices'][0]['message']; u=r.get('usage',{})
print('reasoning_chars',len(m.get('reasoning_content') or ''),'completion_tokens',u.get('completion_tokens'),'finish',r['choices'][0].get('finish_reason'),'content',repr((m.get('content') or '')[:70]))"
  echo "  [$extra] $(python3 -c "import time;print(round(time.time()-$s,1))")s"
done
curl -s -H "Authorization: Bearer $K" -H 'Content-Type: application/json' $U/chat/completions -d "{\"model\":\"$M\",\"max_tokens\":8000,\"reasoning_effort\":\"high\",\"messages\":[{\"role\":\"user\",\"content\":\"Read the file /etc/hostname using the tool.\"}],\"tools\":[{\"type\":\"function\",\"function\":{\"name\":\"read_file\",\"description\":\"Read a file\",\"parameters\":{\"type\":\"object\",\"properties\":{\"path\":{\"type\":\"string\"}},\"required\":[\"path\"]}}}]}" | python3 -c "
import json,sys
r=json.load(sys.stdin); c=(r.get('choices') or [{}])[0]
print('tool: finish',c.get('finish_reason'),'tool_calls',json.dumps((c.get('message') or {}).get('tool_calls'))[:250], str(r.get('message',''))[:200])"
curl -s -H "Authorization: Bearer $K" -H 'Content-Type: application/json' $U/responses -d "{\"model\":\"$M\",\"max_output_tokens\":2000,\"input\":\"Say hi in one word.\"}" | python3 -c "
import json,sys
t=sys.stdin.read()
try:
  r=json.loads(t); print('responses:', r.get('status'), [o.get('type') for o in r.get('output',[])], str(r.get('error'))[:200])
except Exception: print('responses raw:', t[:200])"
ss -ltnp | grep ':30000 '
echo probe done
