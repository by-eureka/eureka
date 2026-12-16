# Real check of the local sandbox: the driver and harness inside the Lean image,
# attempts as uid 1000, model on Bedrock (chat completions, or Converse with WIRE=converse), toy problems.
set -u
. $HOME/.cargo/env
MODEL=${1:-zai.glm-5}
WIRE=${WIRE:-chat}
BASE=${CHAT_BASE_URL:?set CHAT_BASE_URL}
[ "$WIRE" = converse ] && BASE=https://bedrock-runtime.us-west-2.amazonaws.com
OUT=/mnt/lima-colima-eureka/work/local-out-$MODEL
sudo rm -rf $OUT; mkdir -p $OUT
cd ${COLLAB:-$HOME/work/collab}/eureka
cargo build --locked --manifest-path harness/Cargo.toml > /tmp/build.log 2>&1 || { tail -20 /tmp/build.log; exit 1; }
python3 -c '
import json, pathlib, sys
d = pathlib.Path(sys.argv[1])
print(json.dumps({"problems": [{"id": p.stem, "latex": p.read_text()} for p in sorted(d.glob("*.tex"))]}))
' ${COLLAB:-$HOME/work/collab}/dryrun/problems > $OUT.input.json
docker run --rm --user 0 \
  -v ${COLLAB:-$HOME/work/collab}/eureka:/opt/eureka:ro \
  -v $HOME/eureka-target/debug/harness:/usr/local/bin/eureka-harness:ro -v $(readlink -f $HOME/.elan/bin/elan):/usr/local/bin/elan:ro \
  -v ${KEY_FILE:?set KEY_FILE to a Bedrock API key file}:/run/secrets/key:ro \
  -v $OUT.input.json:/data/input/input.json:ro -v $OUT:/data/output \
  -e BASE_URL=$BASE -e MODEL=$MODEL -e LOGPROBS=false \
  -e API_KEY_FILE=/run/secrets/key -e GIT_CONFIG_COUNT=1 -e GIT_CONFIG_KEY_0=safe.directory -e GIT_CONFIG_VALUE_0="*" \
  eureka-lean:dev python3 /opt/eureka/scripts/first-proof.py /data/input/input.json /data/output \
  --work /var/tmp/eureka --harness /usr/local/bin/eureka-harness --packages /project/.lake/packages \
  --budget-hours 0.5 --parallel 2 --leads 1 --referees 1 --rounds 2 --referee-models "${REFEREE_MODELS:-}" \
  -- --sandbox local --sandbox-user 1000:1000 --wire-api $WIRE --effort high --max-turns 40
echo "DRIVER_EXIT=$?"
