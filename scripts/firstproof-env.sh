# Shared by firstproof-prepare.sh and firstproof-run.sh; source it, don't run it.
# Everything a run needs lives in STATE, apart from the packages listed in docs/firstproof-offline.md.
STATE=$(realpath -m -- "${STATE:-$(dirname "${BASH_SOURCE[0]}")/../runs/firstproof}")
PACKAGES=$STATE/packages
# The submission container sets this to `local`: attempts then run without Docker, see harness/src/confine.rs.
BEAM_IMAGE=${BEAM_IMAGE:-eureka-lean:firstproof}
export ELAN_HOME=$STATE/elan CARGO_TARGET_DIR=$STATE/target XDG_CACHE_HOME=$STATE/tex-cache
unset IMAGE EUREKA_DETECTOR
source "$(dirname "${BASH_SOURCE[0]}")/env.sh"
PATH=$STATE/bin:$PATH

die() {
    echo "$*" >&2
    exit 1
}

need() {
    local tool missing=()
    for tool in "$@"; do
        command -v "$tool" >/dev/null || missing+=("$tool")
    done
    [ ${#missing[@]} -eq 0 ] || die "install these on the host first: ${missing[*]}"
}

# Images travel as archives, so a host without internet access can load them.
image_archive() {
    echo "$STATE/images/${1//[:\/]/-}.tar"
}

load_image() {
    [ "$1" != local ] || return 0
    docker image inspect "$1" >/dev/null 2>&1 || docker load --quiet --input "$(image_archive "$1")" >/dev/null
}

now() { date +%s; }
say() { echo "$(date -u +%FT%TZ) $*"; }

pause() {
    # A signal interrupts wait, but not a foreground sleep. A sleep left behind must not
    # hold the lock or the caller's pipe.
    sleep "$1" >/dev/null 2>&1 9>&- &
    wait $! || true
}

# The local model server. Set private to a directory for its key and log before starting it.
# The Engram tables go to host memory. On 80 GB GPUs they leave too little room for the prompt cache, and then the
# server spends most of its time on reading the same long prompts again.
GPUS=${GPUS:-8} PORT=${PORT:-30000} READY_SECONDS=${READY_SECONDS:-5400}
SGLANG_ARGS=${SGLANG_ARGS:---tp $GPUS --ep-size $GPUS --context-length 524288 --mem-fraction-static 0.86 --max-running-requests 96 --chunked-prefill-size 4096 --reasoning-parser deepseek-v41 --tool-call-parser deepseekv41 --trust-remote-code --engram-config '{"placement":"cpu"}' --default-chat-template-kwargs '{"reasoning_effort":100,"thinking_mode":"thinking"}'}
server=eureka-firstproof-sglang local_name=deepseek-flash local_url=http://127.0.0.1:$PORT/v1
serving=''

local_model() {
    weights=$(jq -er .model.path "$STATE/manifest.json") && sglang=$(jq -er .model.server "$STATE/manifest.json")
}

count_gpus() {
    docker run --rm --pull=never --gpus all --entrypoint nvidia-smi "$sglang" -L 2>/dev/null | grep -c '^GPU' || true
}

start_server() {
    # SGLang reads the key from a file, so it never shows up in a process list.
    (
        umask 077
        mkdir -p "$private/server"
        rm -f "$private/server/key" "$private/server/config.yaml"
        head -c 32 /dev/urandom | od -An -v -tx1 | tr -d ' \n' > "$private/server/key"
        printf 'api-key: "%s"\n' "$(cat "$private/server/key")" > "$private/server/config.yaml"
    )
    mkdir -p "$STATE/server-cache"
    serving=1
    # The container has its own network. Only this loopback port reaches the host. The first
    # start compiles GPU kernels for about ten minutes, and the cache keeps them. SGLang ends
    # with status 0 after a crash, so Docker has to restart it whatever the status.
    # shellcheck disable=SC2086
    docker run --detach --pull=never --name "$server" --restart always \
        --gpus all --ipc=host --shm-size 64g --ulimit memlock=-1 --ulimit stack=67108864 \
        --publish "127.0.0.1:$PORT:30000" --env HF_HUB_OFFLINE=1 \
        --volume "$STATE/$weights:/model:ro" --volume "$private/server:/run/eureka:ro" \
        --volume "$STATE/server-cache:/root/.cache" \
        --entrypoint python3 "$sglang" -m sglang.launch_server --config /run/eureka/config.yaml \
        --model-path /model --served-model-name "$local_name" --host 0.0.0.0 --port 30000 $SGLANG_ARGS >/dev/null
}

stop_server() {
    [ -n "$serving" ] || return 0
    local key log
    key=$(cat "$private/server/key")
    log=$(docker logs --tail 1000 "$server" 2>&1) || true
    printf '%s\n' "${log//"$key"/[key]}" > "$private/server.log"
    docker rm -f "$server" >/dev/null || true
    rm -f "$private/server/key" "$private/server/config.yaml"
    serving=''
}

restarts() { docker inspect --format '{{.RestartCount}}' "$server" 2>/dev/null; }

# Start the server if needed and wait until it answers. Give up after five more crashes.
serve() { # END
    [ -n "$serving" ] || start_server || { stop_server; return 1; }
    local until=$(($(now) + READY_SECONDS)) crashes count
    crashes=$(restarts) || crashes=0
    [ "$until" -lt "$1" ] || until=$1
    while [ "$(now)" -lt "$until" ]; do
        if printf 'Authorization: Bearer %s' "$(cat "$private/server/key")" |
            curl --silent --fail --noproxy '*' --max-time 10 --header @- --output /dev/null "$local_url/models"; then
            return 0
        fi
        count=$(restarts) && [ "$count" -lt $((crashes + 5)) ] || break
        pause 10
    done
    stop_server
    say "the model server did not become ready, see $private/server.log"
    return 1
}
