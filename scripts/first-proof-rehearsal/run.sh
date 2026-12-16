set -u
. $HOME/.cargo/env
export PATH=$HOME/.elan/bin:$PATH
OUT=/mnt/lima-colima-eureka/work/dryrun-out
rm -rf $OUT /tmp/model-requests.jsonl
python3 ${COLLAB:-$HOME/work/collab}/dryrun/scripted_model.py 18080 /tmp/model-requests.jsonl &
MODEL_PID=$!
sleep 1
cd ${COLLAB:-$HOME/work/collab}/eureka
env BASE_URL=http://127.0.0.1:18080/v1 MODEL=scripted LOGPROBS=false \
  python3 scripts/first-proof.py ${COLLAB:-$HOME/work/collab}/dryrun/problems $OUT \
  --harness $HOME/eureka-target/debug/harness --packages $HOME/lean-packages-dev \
  --leads 1 --referees 1 --parallel 1 --budget-hours 0.5 -- --no-bearer-auth --max-turns 8 --effort low
echo "DRIVER_EXIT=$?"
kill $MODEL_PID
