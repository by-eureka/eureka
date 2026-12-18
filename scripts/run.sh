#!/usr/bin/env bash
# Start a run in the background.
#
#   scripts/run.sh runs/problem runs/mine [extra harness flags...]
#
# Settings (environment):
#   BASE_URL, MODEL        endpoint and model (default: DeepSeek's API, deepseek-flash)
#   DEEPSEEK_API_KEY       prompted for if missing. Use OPENAI_API_KEY for api.openai.com.
#   AWS_BEARER_TOKEN_BEDROCK   for Amazon Bedrock endpoints
#   API_KEY_FILE           controller rereads this file before each request
#   NO_BEARER_AUTH=true    skip the provider bearer key (also accepts --no-bearer-auth)
#   MAX_TURNS              default 200
#   MAX_OUTPUT_TOKENS      default 200000, reasoning included; input plus output
#                          must fit the server's context window
#   IMAGE                  sandbox image (default: BEAM_IMAGE, eureka-lean:dev)
#   NETWORK                defaults to none; retrieval uses RETRIEVAL_NETWORK
#   RETRIEVAL=1            add the tools from setup-retrieval.sh; defaults IMAGE to
#                          AGENT_IMAGE, eureka-agent:dev (a custom IMAGE must include the retrieval client)
#                          With --tapis-backend, keep IMAGE set to the pod image.
#                          The controller runs the client in AGENT_IMAGE.
#   LOGPROBS=false         explicitly allow missing token probabilities (default: require them)
# Requests, responses, reasoning and stream events are captured for every attempt.
# Run `harness/target/debug/harness --help` for the other flags.
set -euo pipefail
source "$(dirname "$0")/env.sh"
need_harness

if [ $# -lt 2 ]; then
    sed -n '4p' "$0" | sed 's/^#  *//' >&2
    exit 1
fi
problem=$(realpath -- "$1")
run=$(realpath -m -- "$2")
shift 2
if [ -e "$run" ]; then
    echo "$run already exists; use a new run directory" >&2
    exit 1
fi

args=(
    --template "$problem" --store "$run/store"
    --packages "$PACKAGES"
    --model "${MODEL:-deepseek-flash}"
    --max-turns "${MAX_TURNS:-200}" --max-output-tokens "${MAX_OUTPUT_TOKENS:-200000}"
    --dont-give-up --trace "$run/trace.jsonl" --capture-requests
    "--logprobs=${LOGPROBS:-true}"
    --beam-skill "$ROOT/lean-beam/skills/lean-beam"
)
if [ -n "${BASE_URL:-}" ]; then
    args+=(--base-url "$BASE_URL")
fi

configure_auth() {
    local key=DEEPSEEK_API_KEY destination=${BASE_URL:-} previous=''
    for arg in "$@"; do
        case "$arg" in --no-bearer-auth|--api-key-file|--api-key-file=*) return 0 ;; esac
        if [[ "$previous" == --base-url ]]; then destination=$arg; fi
        if [[ "$arg" == --base-url=* ]]; then destination=${arg#*=}; fi
        previous=$arg
    done
    if [[ ${destination,,} =~ ^https://api\.openai\.com\.?(:443)?(/|$) ]]; then
        key=OPENAI_API_KEY
    elif [[ ${destination,,} =~ ^https://bedrock-(runtime(-fips)?|mantle)\. ]]; then
        # The controller validates the full hostname before selecting a token.
        key=AWS_BEARER_TOKEN_BEDROCK
    fi
    if [ "${NO_BEARER_AUTH:-false}" = true ]; then
        args+=(--no-bearer-auth)
    elif [ -n "${API_KEY_FILE:-}" ]; then
        args+=(--api-key-file "$API_KEY_FILE")
    elif [ -z "${!key:-}" ]; then
        read -rsp 'API key: ' "$key"
        echo
        export "$key"
    fi
}
configure_auth "$@"
pods=false
for arg in "$@"; do
    [[ "$arg" != --tapis-backend && "$arg" != --tapis-backend=* ]] || pods=true
done
if [ "${RETRIEVAL:-0}" = 1 ] && $pods; then
    args+=(--image "${IMAGE:?set IMAGE to the versioned TACC pod image}" --network none
           --mcp "$ROOT/tools/retrieval/mcp.json" --tools-image "$AGENT_IMAGE" --tools-network "$RETRIEVAL_NETWORK")
elif [ "${RETRIEVAL:-0}" = 1 ]; then
    args+=(--image "${IMAGE:-$AGENT_IMAGE}" --network "${NETWORK:-$RETRIEVAL_NETWORK}" --mcp "$ROOT/tools/retrieval/mcp.json")
else
    args+=(--image "${IMAGE:-$BEAM_IMAGE}" --network "${NETWORK:-none}")
fi

mkdir -p "$run/store"
nohup "$HARNESS" "${args[@]}" "$@" > "$run/run.log" 2>&1 &
echo $! > "$run/pid"
echo "Started (pid $!). Log: $run/run.log"
echo "Watch it with: scripts/watch.sh $run"
