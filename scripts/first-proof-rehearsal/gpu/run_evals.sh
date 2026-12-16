#!/bin/bash
# On the GPU box: DeepSeek V4.1 Flash one-shot on Batch 3 and as a referee, against the
# local SGLang server. Results go to s3://BUCKET/results/dsflash-evals/.
set -u
BUCKET=${BUCKET:?set BUCKET to your results bucket}
W=/root/evalwork; mkdir -p $W && cd $W
aws s3 cp s3://$BUCKET/code/evalbundle.tar.gz . --quiet && tar -xzf evalbundle.tar.gz
export HOME=$W/home CHAT_BASE_URL=http://127.0.0.1:30000/v1 CHAT_API_KEY_FILE=/root/sgl/key
# Max reasoning effort, as DeepSeek's own evals; temperature 1.0 / top_p 0.95 as its README.
export CHAT_EXTRA_BODY='{"chat_template_kwargs": {"reasoning_effort": 100, "thinking_mode": "thinking"}, "temperature": 1.0, "top_p": 0.95}'
cd $HOME/work/collab/dryrun/eval
sync() { aws s3 sync $HOME/work/collab/dryrun/eval s3://$BUCKET/results/dsflash-evals/ --quiet --exclude '*.py' --exclude '__pycache__/*'; }
( while sleep 300; do sync; done ) & S=$!
python3 -I oneshot.py --models deepseek-flash --workers 10 > oneshot-run.log 2>&1
python3 -I referee_test.py --models deepseek-flash --workers 20 > referee-run.log 2>&1
kill $S; sync; echo "evals done $(date -u +%T)" >> oneshot-run.log; sync
