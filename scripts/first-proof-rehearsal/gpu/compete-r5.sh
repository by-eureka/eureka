#!/bin/bash
# SECRETS_NAME picks the secrets file in code/ (default secrets.env). CODE_NAME picks the code tarball (default code.tar.gz).
# compete-r5.sh: per-run HOME_DIR, image tag and container names, so it can follow another run on the same box.
# The First Proof dress rehearsal on the instance, as First Proof's run.sh does it:
# unpack the submission, docker build at its root, a 30-minute smoke test on other
# problems, then one scored run with the hardware.json timeout. Run as root.
#
#   compete-r3.sh BUCKET RUN [all|smoke|scored]   (smoke runs the smoke and stop tests)
#
# Rehearsal 3 (self-hosted model): the model server runs on this same GPU host, bound to
# 127.0.0.1:30000, so the container uses host networking. It is capped at First Proof's
# r7i.2xlarge size (8 vCPU, 64 GB). The server key is in /root/sgl (root only), mounted
# read-only, and secrets.env names it with API_KEY_FILE.
# A real submission puts a provider key straight into secrets.env.
set -u
BUCKET=$1 RUN=$2 STAGE=${3:-all}
HOME_DIR=/home/ubuntu/rehearsal-$RUN
RESULTS=$HOME_DIR/results
mkdir -p "$RESULTS" && cd "$HOME_DIR"
sync_results() { aws s3 sync "$RESULTS" "s3://$BUCKET/results/$RUN/" --quiet --exclude '*/work/*'; }
( while sleep 600; do sync_results; done ) &
SYNCER=$!
log() { echo "$(date -u +%FT%TZ) $*" | tee -a "$RESULTS/rehearsal.log"; }

log "fetch submission"
aws s3 cp "s3://$BUCKET/code/${CODE_NAME:-code.tar.gz}" code.tar.gz --quiet
aws s3 cp "s3://$BUCKET/code/input.json" input.json --quiet
aws s3 cp "s3://$BUCKET/code/smoke.json" smoke.json --quiet
aws s3 cp "s3://$BUCKET/code/${SECRETS_NAME:-secrets.env}" secrets.env --quiet
rm -rf code && mkdir code && tar -xzf code.tar.gz -C code
TIMEOUT_MINUTES=$(jq -r '.timeout_minutes // 1440' code/hardware.json)
GIT_COMMIT=$(cat code/COMMIT 2>/dev/null || echo unknown)

log "docker build"
BUILD_START=$(date +%s)
( cd code && docker build -t "submitter-$RUN" . ) > "$RESULTS/build.log" 2>&1
BUILD_EXIT=$?
log "build exit $BUILD_EXIT after $(( $(date +%s) - BUILD_START ))s"
[ "$BUILD_EXIT" -eq 0 ] || { sync_results; kill $SYNCER; exit 1; }
docker image inspect "submitter-$RUN" --format '{{.Size}}' > "$RESULTS/image-size.txt"

run_container() {  # name input timeout_minutes
    # The output directory is synced to S3 while the container runs.
    local name=$1 input=$2 minutes=$3 out=$RESULTS/$1/output
    rm -rf "$RESULTS/$name" && mkdir -p "$out"
    local start; start=$(date +%s)
    timeout $(( minutes * 60 )) docker run --rm --name "eureka-$RUN-$name" \
        -v "$HOME_DIR/$input:/data/input/input.json:ro" \
        -v "$out:/data/output" \
        -v /root/sgl:/run/secrets:ro --network host --cpus 8 --memory 64g --memory-swap 64g \
        --env-file "$HOME_DIR/secrets.env" \
        "submitter-$RUN" > "$RESULTS/$name/stdout.log" 2> "$RESULTS/$name/stderr.log"
    local code=$?
    # If the client left on the timeout's SIGTERM, the container still gets SIGTERM, then SIGKILL.
    docker stop -t 60 "eureka-$RUN-$name" > /dev/null 2>&1
    local runtime=$(( $(date +%s) - start ))
    cat > "$RESULTS/$name/run-metadata.json" <<META
{"run": "$name", "git_commit": "$GIT_COMMIT", "instance_type": "$(curl -s -H "X-aws-ec2-metadata-token: $(curl -s -X PUT http://169.254.169.254/latest/api/token -H 'X-aws-ec2-metadata-token-ttl-seconds: 60')" http://169.254.169.254/latest/meta-data/instance-type)", "exit_code": $code, "runtime_seconds": $runtime, "timeout_minutes": $minutes, "output_files": $(ls -1 "$out" | wc -l)}
META
    log "$name exit $code after ${runtime}s"
    sync_results
}

[ "$STAGE" = scored ] || run_container smoke smoke.json 30
# The stop path: a 4-minute limit ends this run with the timeout's SIGTERM, as at the deadline.
[ "$STAGE" = scored ] || run_container stop smoke.json 4
[ "$STAGE" = smoke ] || run_container scored input.json "$TIMEOUT_MINUTES"
log "done"
kill $SYNCER
sync_results
