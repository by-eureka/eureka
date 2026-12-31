#!/usr/bin/env bash
# Answer a directory of LaTeX questions within one wall-clock budget. Run firstproof-prepare.sh first.
#
#   scripts/firstproof-run.sh [--dry-run] [--base-url URL --api-key-file FILE --model ID] QUESTIONS ANSWERS
#
# Without the endpoint options this serves the prepared weights on 127.0.0.1 and needs no internet.
# With them it calls that Chat Completions endpoint and needs no GPU. --dry-run checks the host
# and prints the plan. ANSWERS holds one .tex per question from the start: "No solution claimed."
# until an article passes review. Repeat the same command to resume. The clock keeps running.
# Settings (environment):
#   STATE             prepared directory (default: runs/firstproof)
#   WORK              private evidence and logs (default: ANSWERS.work)
#   BUDGET_SECONDS    whole run from its first start, model loading included (default 86400)
#   RESERVE_SECONDS   end of the budget kept for late audits and articles (default 3600)
#   READY_SECONDS     longest wait for the model server, within the budget (default 5400)
#   JOBS              Lean workers at once (default: 2 CPUs and 14 GiB each, at most 64)
#   SEEDS             independent tries per question at once (default: 4, or 1 with an endpoint)
#   PROOF_TOKENS      output allowance per try (default 20000000)
#   MAX_OUTPUT_TOKENS per reply, reasoning included (default 131072)
#   EFFORT            worker reasoning effort (default max). Empty omits the field, and the local Flash
#                     server then answers without thinking
#   PLANNER_EFFORT    strategist reasoning effort (default max)
#   DEFINITIONS       N asks the model for N notes on the exact definitions behind each question first (default 0)
#   ONESHOT           plain-language attempts per question, for the ones without a Lean proof (default 0, off)
#   ONESHOT_JOBS      requests at once for those (default 24)
#   REVISIONS         times that a rejected attempt goes back to its author with the report (default 0)
#   TEAM_ROUNDS       rounds of new attempts, 16 per question, that start from notes on the failed ones (default 0)
#   SECOND_MODEL      another model at the same endpoint that reads an article before it counts, and can turn it down
#                     (default: none)
#   PAPERS            1 also looks for published results on arXiv, which the articles of ONESHOT may cite (default 0).
#                     It searches STATE/arxiv.db if scripts/arxiv-index.py has written that
#   LEAN_READERS      sessions that compare a proved Lean theorem with its question before the article counts (default 0).
#                     If most of them find a gap, they hold the article back. As many others read the article alone.
#                     If most of those miss a step, it does not replace an answer in plain language
#   PAPERS_BEFORE     YYYYMMDD hides newer papers, for a fair test on questions whose answers are out by now
#   GPUS, PORT        for the local server (default 8 and 30000)
#   SGLANG_ARGS       replaces the model flags in firstproof-env.sh, split on spaces
set -euo pipefail
source "$(dirname "$0")/firstproof-env.sh"
shopt -s nullglob

usage() {
    sed -n '4p' "$0" | sed 's/^#  *//' >&2
    exit 2
}

clock=$(now)
dry='' base_url='' key_file='' model='' paths=()
while [ $# -gt 0 ]; do
    case "$1" in
        --dry-run) dry=1 ;;
        --base-url | --api-key-file | --model)
            [ -n "${2:-}" ] || usage
            case "$1" in
                --base-url) base_url=$2 ;;
                --api-key-file) key_file=$2 ;;
                --model) model=$2 ;;
            esac
            shift ;;
        -*) usage ;;
        *) paths+=("$1") ;;
    esac
    shift
done
[ ${#paths[@]} -eq 2 ] || usage
hosted=$base_url$key_file$model
[ -z "$hosted" ] || [[ -n $base_url && -n $key_file && -n $model ]] || usage
questions=$(realpath -e -- "${paths[0]}")
answers=$(realpath -m -- "${paths[1]}")
work=$(realpath -m -- "${WORK:-$answers.work}")
scratch=''
if [ -n "$dry" ]; then
    scratch=$(mktemp -d)
    trap 'rm -rf -- "$scratch"' EXIT
    answers=$scratch/answers work=$scratch/work
fi

names=()
for file in "$questions"/*.tex; do names+=("${file##*/}"); done
[ ${#names[@]} -gt 0 ] || die "no .tex questions in $questions"
[ "$answers" != "$questions" ] || die "choose a separate directory for the answers"
for file in "$answers"/*.tex; do
    [ -e "$questions/${file##*/}" ] || die "$file matches no question; use a new answer directory"
done

# The harness publishes its edition once, at the very end, so a kill would leave nothing.
# Write every abstention now. Each finished article replaces its own in one rename.
blank=$ROOT/examples/firstproof/blank.tex
put() {
    cp -- "$1" "$answers/.$2.part"
    mv -f -- "$answers/.$2.part" "$answers/$2"
}
mkdir -p -- "$answers"
for name in "${names[@]}"; do
    [ -e "$answers/$name" ] || put "$blank" "$name"
done

run=$work/run plain=$work/oneshot/accepted  # work/plain has the articles from there that are in the answers
child='' helper='' reader='' defined='' closing=''

# Questions without a Lean proof. A plain-language answer leaves its question open.
unanswered() {
    local name
    for name in "${names[@]}"; do
        ! cmp -s "$blank" "$answers/$name" && ! cmp -s "$plain/$name" "$answers/$name" &&
            ! cmp -s "$work/plain/$name" "$answers/$name" || echo "$name"
    done
}

# Whether the readers let an article with a Lean proof through. At the end it also counts if they never got to it,
# because most Lean answers are right.
cleared() { # DIGEST
    [ "${LEAN_READERS:-0}" -gt 0 ] || return 0
    [ ! -e "$work/lean/$1.gap" ] || return 1
    [ -n "$closing" ] || [ -e "$work/lean/$1.ok" ]
}

# results.json lists each question as it finishes. Copy an article only if its bytes match the
# digest recorded after the audit, the page check and both reviews. It also replaces a plain-language answer.
collect() {
    local digest name file
    for name in "${names[@]}"; do
        # A better version may replace an answer in plain language, but never one with a Lean proof.
        if [ -s "$plain/$name" ] && ! cmp -s "$plain/$name" "$answers/$name"; then
            if cmp -s "$blank" "$answers/$name"; then
                put "$plain/$name" "$name"
                say "answered $name in plain language, without a Lean proof"
            elif cmp -s "$work/plain/$name" "$answers/$name"; then
                put "$plain/$name" "$name"
                say "answered $name again, with a better version in plain language"
            else
                continue
            fi
            mkdir -p "$work/plain"
            cp "$answers/$name" "$work/plain/$name"
        fi
    done
    [ -s "$run/results.json" ] || return 0
    jq -r 'to_entries[] | select(.value.status == "verified" and .value.writeup.status == "draft")
           | [.value.writeup.tex_sha256, .key] | @tsv' "$run/results.json" |
        while IFS=$'\t' read -r digest name; do
            cleared "$digest" || continue
            # An article that leaves a step to Lean only fills an empty place, and an article in plain language may replace it.
            [ ! -e "$work/lean/$digest.thin" ] || cmp -s "$blank" "$answers/$name" || continue
            for file in "$run"/p*/translation-*/writeup/*/build-*/main.tex; do
                if [ "$(sha256sum < "$file")" = "$digest  -" ]; then
                    cmp -s "$file" "$answers/$name" || { put "$file" "$name" && say "answered $name"; }
                    [ ! -e "$work/lean/$digest.thin" ] || { mkdir -p "$work/plain" && cp "$file" "$work/plain/$name"; }
                    break
                fi
            done
        done
}

# A killed harness leaves its Lean sandboxes behind. All of them mount these packages.
# Local ones are processes of high user ids, which harness/src/confine.rs hands out.
sweep() {
    local id
    if [ "$BEAM_IMAGE" = local ]; then
        ps -eo pid=,uid= | awk '$2 >= 268435456 { print $1 }' | xargs -r kill -KILL 2>/dev/null || true
        return 0
    fi
    for id in $(docker ps -aq --filter label=harness.run); do
        if docker inspect --format '{{range .Mounts}}{{.Source}} {{end}}' "$id" | grep -qF "$PACKAGES "; then
            docker rm -f "$id" >/dev/null
        fi
    done
}

stop_harness() { # GRACE_SECONDS
    [ -n "$child" ] || return 0
    local waited=0
    kill -TERM "$child" 2>/dev/null || true
    while [ "$waited" -lt "$1" ] && kill -0 "$child" 2>/dev/null; do
        pause 1
        waited=$((waited + 1))
    done
    kill -KILL "$child" 2>/dev/null || true
}

ask() { # ACTION OUT [OPTION...]
    exec setpriv --pdeathsig TERM python3 -I "$ROOT/scripts/firstproof-ask.py" "$1" --out "$2" "${@:3}" \
        --questions "$work/questions" --base-url "$base_url" --api-key-file "$key_file" --model "$model" 9>&-
}

# Read the theorems that Lean has proved, next to the proof search.
start_reader() {
    [ "${LEAN_READERS:-0}" -gt 0 ] && [ -z "$reader" ] || return 0
    ask lean "$work/lean" --results "$run/results.json" --notes "$work/definitions" --papers "$work/papers" \
        --papers-wait "$([ "${PAPERS:-0}" -gt 0 ] && echo 7200 || echo 0)" --samples "$LEAN_READERS" >> "$work/lean.log" 2>&1 &
    reader=$!
}

# Ask for whole articles next to the proof search. It waits out a server that restarts.
start_helper() {
    [ "${ONESHOT:-0}" -gt 0 ] && [ -z "$helper" ] || return 0
    local search=(--before "${PAPERS_BEFORE:-}") papers=()
    if [ "${PAPERS:-0}" -gt 0 ]; then
        if [ -s "$STATE/arxiv.db" ]; then
            search+=(--arxiv-index "$STATE/arxiv.db")
        else
            say "no index of arXiv in $STATE, so the search for papers asks arXiv itself, which finds less"
        fi
        papers=(--papers "$work/papers" "${search[@]}")
    fi
    (
        # The authors do not wait for arXiv. Each new attempt and each revision reads the papers that are there by then.
        [ ${#papers[@]} -eq 0 ] ||
            ask papers "$work/papers" --notes "$work/definitions" --jobs 32 "${search[@]}" &
        ask answer "$work/oneshot" --notes "$work/definitions" ${papers[@]+"${papers[@]}"} --samples "$ONESHOT" \
            --jobs "${ONESHOT_JOBS:-24}" --revisions "${REVISIONS:-0}" --rounds "${TEAM_ROUNDS:-0}" \
            ${SECOND_MODEL:+--second-model "$SECOND_MODEL"}
    ) >> "$work/oneshot.log" 2>&1 &
    helper=$!
}

# The notes belong to the pinned input, so the first pass waits for them, at most 45 minutes. Later ones reuse them.
define_terms() {
    local pid waited=0 note
    if [ "${DEFINITIONS:-0}" -gt 0 ] && [ ! -e "$work/defined" ] && [ ! -e "$run" ]; then
        ask define "$work/definitions" --jobs 32 --samples "$DEFINITIONS" >> "$work/definitions.log" 2>&1 &
        pid=$!
        while kill -0 "$pid" 2>/dev/null && [ "$waited" -lt 2700 ]; do
            pause 10
            waited=$((waited + 10))
        done
        kill "$pid" 2>/dev/null || true
        wait "$pid" || true
    fi
    touch "$work/defined"
    for note in "$work"/definitions/*.md; do
        swarm+=(--references "$work/definitions")
        break
    done
}

# Run or resume the swarm until END. It cancels itself then and may need a while to drain.
pass() { # END
    local end=$1 first pid
    # An earlier harness that lost its script is on its way out.
    [ ! -e "$run/batch.lock" ] || flock --wait 900 "$run/batch.lock" true || return 1
    sweep
    first=$(jq . "$run/started.json" 2>/dev/null) || first=$(now)
    setpriv --pdeathsig TERM "$HARNESS" "${swarm[@]}" --seconds $((end - first)) \
        --writeups "$work/editions/$(now)" >> "$work/harness.log" 2>&1 9>&- &
    pid=$! child=$!
    while kill -0 "$pid" 2>/dev/null; do
        pause 30
        collect || true
        [ "$(now)" -lt $((end + 600)) ] || stop_harness 0
    done
    wait "$pid" || true
    child=''
    collect || true
}

finish() {
    local status=$?
    trap '' INT TERM HUP
    set +e
    closing=1
    collect
    [ -z "$helper" ] || kill "$helper" 2>/dev/null
    [ -z "$reader" ] || kill "$reader" 2>/dev/null
    stop_server
    stop_harness 60
    collect
    sweep
    local open=0 name note=''
    for name in "${names[@]}"; do ! cmp -s "$blank" "$answers/$name" || open=$((open + 1)); done
    [ "${ONESHOT:-0}" -eq 0 ] || note=", $(($(unanswered | wc -l) - open)) of them without a Lean proof"
    say "$((${#names[@]} - open)) of ${#names[@]} questions answered in $answers$note"
    exit "$status"
}

[ -s "$STATE/manifest.json" ] || die "$STATE is not prepared; run scripts/firstproof-prepare.sh first"
need jq git curl prlimit pdfinfo tectonic setpriv flock
[ "${ONESHOT:-0}" -eq 0 ] && [ "${DEFINITIONS:-0}" -eq 0 ] && [ "${LEAN_READERS:-0}" -eq 0 ] || need python3
need_harness
if [ "$BEAM_IMAGE" != local ] || [ -z "$hosted" ]; then
    need docker
    docker info >/dev/null || die "cannot use Docker as $(id -un)"
fi
systemd-run --user --wait --pipe --quiet true ||
    die "the verifier needs a systemd user session; try: loginctl enable-linger $(id -un)"
bwrap --unshare-all --ro-bind / / -- true || die "bubblewrap needs unprivileged user namespaces"

mkdir -p -- "$work"
chmod 700 "$work"
exec 9> "$STATE/lock"
flock --nonblock 9 || die "another run is using $STATE"
load_image "$BEAM_IMAGE"
if [ -n "$hosted" ]; then
    key_file=$(realpath -e -- "$key_file")
    [ -s "$key_file" ] && [ -r "$key_file" ] || die "cannot read a key from $key_file"
    [ -z "$(find "$key_file" -perm /077)" ] || echo "warning: other users may be able to read $key_file" >&2
else
    local_model || die "$STATE has no weights; run scripts/firstproof-prepare.sh without --hosted"
    load_image "$sglang"
    found=$(count_gpus)
    [ "$found" -ge "$GPUS" ] || die "containers see $found GPUs, the model needs $GPUS"
    # A site proxy must not get the loopback requests.
    unset http_proxy HTTP_PROXY https_proxy HTTPS_PROXY all_proxy ALL_PROXY
    base_url=$local_url model=$local_name key_file=$work/server/key private=$work
fi

# One unreadable file would stop the whole batch, so it keeps its abstention instead.
rm -rf -- "$work/questions.new"
mkdir "$work/questions.new"
for name in "${names[@]}"; do
    file=$questions/$name
    if [[ $name != *[[:cntrl:]]* ]] && grep -q '[^[:space:]]' "$file" && iconv -f UTF-8 -t UTF-8 "$file" >/dev/null 2>&1 &&
        [ "$(tr -d '\0' < "$file" | wc -c)" -eq "$(wc -c < "$file")" ] && [ "$(wc -c < "$file")" -le 4194304 ]; then
        cp -- "$file" "$work/questions.new/$name"
    else
        echo "warning: skipping $name, expected UTF-8 text of at most 4 MiB" >&2
    fi
done
if [ -e "$work/questions" ]; then
    diff -r "$work/questions" "$work/questions.new" >/dev/null || die "the questions changed; use a new answer directory"
    rm -rf -- "$work/questions.new"
else
    mv "$work/questions.new" "$work/questions"
fi

[ -s "$work/started" ] || echo "$clock" > "$work/started"
deadline=$(($(cat "$work/started") + ${BUDGET_SECONDS:-86400}))
search_end=$((deadline - ${RESERVE_SECONDS:-3600}))
last_end=$((deadline - 900)) # ten minutes to drain, five to stop the server
jobs=${JOBS:-$(awk -v cpus="$(nproc)" '/^MemTotal/ {
    n = int($2 / 1048576 / 14); m = int(cpus / 2); if (m < n) n = m; if (n > 64) n = 64; if (n < 1) n = 1; print n }' /proc/meminfo)}
seeds=${SEEDS:-$([ -n "$hosted" ] && echo 1 || echo 4)}
tries=$((${#names[@]} * seeds))
[ "$jobs" -ge "$tries" ] || echo "warning: $jobs workers for $tries tries, so some must wait for a slot" >&2

# These follow "Let one deployment do the planning and proving" in examples/firstproof/strategy.md.
reply=${MAX_OUTPUT_TOKENS:-131072}
jq -n --arg model "$model" --arg effort "${PLANNER_EFFORT:-max}" --argjson reply "$reply" --arg index "$STATE/catalog.db" \
    '{provider:"worker", model:$model, effort:$effort, max_sessions:4, max_turns:24, max_output_tokens:$reply,
      library_index:$index, lean_experiments:10, outline_review_turns:24, peer_questions:{max_calls:3, max_turns:16}}' \
    > "$work/planner.json"
swarm=(swarm latex --input "$work/questions" --run "$run" --packages "$PACKAGES" --image "$BEAM_IMAGE"
    --wire-api chat --base-url "$base_url" --api-key-file "$key_file" --model "$model" --logprobs=false
    --effort "${EFFORT-max}" --max-output-tokens "$reply" --max-turns 200 --attempts 5 --rounds 1000 --seeds "$seeds" --jobs "$jobs"
    --proof-tokens "${PROOF_TOKENS:-20000000}" --math-planner "$work/planner.json"
    --decompose 32 --review-lemmas --challenge-stalled --review-proof)
cd "$ROOT" # the harness finds the Beam skill from here

if [ -n "$dry" ]; then
    echo "${#names[@]} questions, $seeds tries each, $jobs workers, model $model at $base_url"
    echo "proof search for $((search_end - clock)) s, late articles for $((last_end - search_end)) s, all stopped by $((deadline - clock)) s"
    printf '%q ' "$HARNESS" "${swarm[@]}"
    echo
    exit 0
fi
trap finish EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP
[ -n "$hosted" ] || docker rm -f "$server" >/dev/null 2>&1 || true
collect || true

# A pass ends early if every question gave up, the model went away or the harness crashed.
# Another one resumes from the saved proofs, with a fresh round of attempts. Stop after
# twelve short passes in a row. A server that never comes up counts for four of them.
short=0
while [ -n "$(unanswered)" ]; do
    began=$(now)
    end=$search_end
    [ "$began" -lt $((end - 300)) ] || end=$last_end
    [ "$began" -lt $((end - 300)) ] || break
    say "$(unanswered | wc -l) questions open, $((deadline - began)) s left"
    count=4
    if [ -n "$hosted" ] || serve "$end"; then
        count=1
        [ -n "$defined" ] || define_terms
        defined=1
        start_helper
        start_reader
        pass "$end" || true
        [ $(($(now) - began)) -lt 900 ] || short=0 count=0
    fi
    short=$((short + count))
    [ "$short" -lt 12 ] || break
    [ "$count" -eq 0 ] || [ "$(now)" -ge "$end" ] || { say "that pass ended early, see $work/harness.log"; pause $((60 * short)); }
done
while [ -n "$helper" ] && kill -0 "$helper" 2>/dev/null && [ -n "$(unanswered)" ] && [ "$(now)" -lt "$last_end" ]; do
    pause 30
    collect || true
done
editions=("$work"/editions/*/manifest.json)
[ ${#editions[@]} -gt 0 ] || [ -z "$(unanswered)" ] || die "no pass finished, see $work/harness.log"
