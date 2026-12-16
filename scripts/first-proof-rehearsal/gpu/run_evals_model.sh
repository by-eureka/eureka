#!/bin/bash
# On a GPU box: one-shot on Batch 3, then the referee benchmark (v1 and adversarial prompts),
# against the local SGLang server. Results sync to s3://BUCKET/results/TAG-evals/.
#   run_evals_model.sh MODEL TAG [EXTRA_BODY_JSON]
set -u
MODEL=$1 TAG=$2 EXTRA=${3:-'{}'}
BUCKET=${BUCKET:?set BUCKET to your results bucket}
W=/root/evalwork-$TAG; mkdir -p $W && cd $W
aws s3 cp s3://$BUCKET/code/evalbundle.tar.gz . --quiet && tar -xzf evalbundle.tar.gz
export HOME=$W/home CHAT_BASE_URL=http://127.0.0.1:30000/v1 CHAT_API_KEY_FILE=/root/sgl/key CHAT_EXTRA_BODY="$EXTRA"
cd $HOME/work/collab/dryrun/eval
sync() { aws s3 sync $HOME/work/collab/dryrun/eval s3://$BUCKET/results/$TAG-evals/ --quiet --exclude '*.py' --exclude '__pycache__/*'; }
( while sleep 300; do sync; done ) & S=$!
echo "start $(date -u +%T) model=$MODEL extra=$EXTRA" > evals-$TAG.log
python3 -I oneshot.py --models $MODEL --workers 10 > oneshot-run.log 2>&1
echo "oneshot done $(date -u +%T)" >> evals-$TAG.log
python3 -I referee_test.py --models $MODEL --workers 20 > referee-run.log 2>&1
echo "referee v1 done $(date -u +%T)" >> evals-$TAG.log
python3 -I referee_test.py --models $MODEL --workers 20 --prompt-variant adversarial > referee-adv-run.log 2>&1
echo "referee adversarial done $(date -u +%T)" >> evals-$TAG.log
kill $S; sync
echo "evals done $(date -u +%T)" >> evals-$TAG.log; sync
