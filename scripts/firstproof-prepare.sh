#!/usr/bin/env bash
# Download and build everything a First Proof run needs. This step uses the internet.
#
#   scripts/firstproof-prepare.sh [--hosted]
#
# --hosted leaves out the weights and the model server, for a run against a model endpoint.
# Otherwise the server starts once if the GPUs are here, so that its compiled kernels are cached.
# Repeat the same command to resume after a failure. Use a new STATE for another checkout.
# Settings (environment):
#   STATE            output directory, also read by firstproof-run.sh (default: runs/firstproof)
#   MODEL_REPO       Hugging Face repository (default: deepseek-ai/DeepSeek-V4.1-Flash)
#   MODEL_REVISION   full commit ID in that repository
#   SGLANG_SOURCE    model server image, pinned by digest
#   GPUS, PORT, READY_SECONDS, SGLANG_ARGS   for that start, as in firstproof-run.sh
set -euo pipefail
source "$(dirname "$0")/firstproof-env.sh"
cd "$ROOT"

hosted=
case "$*" in
    '') ;;
    --hosted) hosted=1 ;;
    *) sed -n '4p' "$0" | sed 's/^#  *//' >&2; exit 2 ;;
esac
MODEL_REPO=${MODEL_REPO:-deepseek-ai/DeepSeek-V4.1-Flash}
MODEL_REVISION=${MODEL_REVISION:-314113f8a7dadb388215396ba5fbee2c610a04d6}
SGLANG_SOURCE=${SGLANG_SOURCE:-lmsysorg/sglang@sha256:02dea624d027bf1ecd8bbab4638b7c8481f8bb90a882c5b187e609c6b7110c97}
RUST=1.98.1
RUSTUP=1.29.0
ELAN=4.5.0
TECTONIC=0.17.0
HF_HUB=2.8.0
[[ $MODEL_REVISION =~ ^[0-9a-f]{40}$ ]] || die "MODEL_REVISION must be a full commit ID"
[[ $SGLANG_SOURCE =~ @sha256:[0-9a-f]{64}$ ]] || die "SGLANG_SOURCE must end in a sha256 digest"
[ "$(uname -m)" = x86_64 ] || die "the pinned downloads are for x86_64"
need docker git curl jq python3 cc tar sha256sum bwrap systemd-run prlimit pdfinfo flock
docker info >/dev/null || die "cannot use Docker as $(id -un)"
mkdir -p "$STATE"/{bin,downloads,images,models}
exec 9> "$STATE/lock"
flock --nonblock 9 || die "a run is using $STATE"

fetch() { # URL SHA256 FILE
    [ ! -s "$3" ] || return 0
    curl --proto '=https' --fail --silent --show-error --location --retry 5 --output "$3.part" "$1"
    echo "$2  $3.part" | sha256sum --check --quiet --strict
    mv "$3.part" "$3"
}

save_image() {
    local archive
    archive=$(image_archive "$1")
    [ ! -s "$archive" ] || return 0
    docker save --output "$archive.part" "$1"
    mv "$archive.part" "$archive"
}

echo "== Rust and Lean toolchains"
export RUSTUP_HOME=$STATE/rustup CARGO_HOME=$STATE/cargo RUSTUP_TOOLCHAIN=$RUST
export PATH=$CARGO_HOME/bin:$PATH
if [ ! -x "$CARGO_HOME/bin/rustup" ]; then
    fetch "https://static.rust-lang.org/rustup/archive/$RUSTUP/x86_64-unknown-linux-gnu/rustup-init" \
        4acc9acc76d5079515b46346a485974457b5a79893cfb01112423c89aeb5aa10 "$STATE/downloads/rustup-init"
    chmod +x "$STATE/downloads/rustup-init"
    RUSTUP_INIT_SKIP_PATH_CHECK=yes "$STATE/downloads/rustup-init" -y --no-modify-path --default-toolchain none
fi
rustup toolchain install "$RUST" --profile minimal
lean=$(cat examples/simple/lean-toolchain)
if [ ! -x "$ELAN_HOME/bin/elan" ]; then
    fetch "https://github.com/leanprover/elan/releases/download/v$ELAN/elan-x86_64-unknown-linux-gnu.tar.gz" \
        797beeb1244d07a6887942f85b32b5c03339c5a69adbb24ffa6ca747eb6bd5e4 "$STATE/downloads/elan.tar.gz"
    tar -xzf "$STATE/downloads/elan.tar.gz" -C "$STATE/downloads"
    "$STATE/downloads/elan-init" -y --no-modify-path --default-toolchain none
fi
[ -d "$ELAN_HOME/toolchains/$(sed -e 's|/|--|g' -e 's|:|---|g' <<< "$lean")" ] || elan toolchain install "$lean"

echo "== Harness, Lean image and Mathlib packages"
[ ! -e .git ] || git submodule update --init --recursive
scripts/build.sh --detector
export PACKAGES
[ -d "$PACKAGES" ] || scripts/setup-runtime.sh
save_image "$BEAM_IMAGE"
[ -s "$STATE/catalog.db" ] || "$HARNESS" swarm index --source "$PACKAGES/mathlib/Mathlib" \
    --exclude FirstProof --exclude 1stProof --output "$STATE/catalog.db"

echo "== Tectonic and its offline cache"
if [ ! -x "$STATE/bin/tectonic" ]; then
    fetch "https://github.com/tectonic-typesetting/tectonic/releases/download/tectonic%40$TECTONIC/tectonic-$TECTONIC-x86_64-unknown-linux-musl.tar.gz" \
        8533d07f9ccbd7a65824b9e0459041bca34af1eb33daba48f59215593753a3b7 "$STATE/downloads/tectonic.tar.gz"
    tar -xzf "$STATE/downloads/tectonic.tar.gz" -C "$STATE/bin"
fi
mkdir -p "$XDG_CACHE_HOME" "$STATE/tex-check"
for only_cached in '' --only-cached; do
    for document in warmup blank; do
        tectonic --untrusted $only_cached -o "$STATE/tex-check" "examples/firstproof/$document.tex"
    done
done

model=null
if [ -z "$hosted" ]; then
    echo "== Model server and weights"
    sglang=eureka-sglang:${SGLANG_SOURCE##*:}
    if [ ! -s "$(image_archive "$sglang")" ]; then
        docker pull "$SGLANG_SOURCE"
        docker tag "$SGLANG_SOURCE" "$sglang"
        save_image "$sglang"
    fi
    if [ ! -x "$STATE/hf/bin/hf" ]; then
        python3 -m venv "$STATE/hf"
        "$STATE/hf/bin/pip" install --quiet "huggingface_hub[hf_xet]==$HF_HUB"
    fi
    weights=models/$(basename "$MODEL_REPO")-$MODEL_REVISION
    HF_HOME=$STATE/hf-home "$STATE/hf/bin/hf" download "$MODEL_REPO" --revision "$MODEL_REVISION" \
        --local-dir "$STATE/$weights"
    if [ ! -s "$STATE/$weights.sha256" ]; then
        (cd "$STATE" && find "$weights" -type f -not -path '*/.cache/*' -print0 |
            xargs -0 -P 8 -n 1 sha256sum | sort -k 2) > "$STATE/$weights.sha256.part"
        mv "$STATE/$weights.sha256.part" "$STATE/$weights.sha256"
    fi
    # Kernels depend on the GPUs, so another machine cannot compile them for the run.
    warmed="$sglang $weights"
    load_image "$sglang"
    if [ "$(cat "$STATE/warmed" 2>/dev/null)" = "$warmed" ]; then
        echo "The compiled kernels are already cached."
    elif [ "$(count_gpus)" -ge "$GPUS" ]; then
        echo "Starting the model server once to compile its kernels. Allow 20 minutes or more."
        private=$STATE/warm-up
        mkdir -p "$private"
        trap stop_server EXIT
        docker rm -f "$server" >/dev/null 2>&1 || true
        serve $(($(now) + READY_SECONDS)) || exit 1
        stop_server
        # The server runs as root. Hand the cache over so that it can be copied.
        docker run --rm --pull=never --volume "$STATE/server-cache:/cache" --entrypoint chown "$sglang" \
            -R "$(id -u):$(id -g)" /cache
        echo "$warmed" > "$STATE/warmed"
    else
        echo "No $GPUS GPUs here, so the first run has to compile the kernels. That takes about 10 minutes of its budget."
    fi
    model=$(jq -n --arg repo "$MODEL_REPO" --arg revision "$MODEL_REVISION" --arg path "$weights" \
        --arg source "$SGLANG_SOURCE" --arg server "$sglang" \
        '{repo:$repo, revision:$revision, path:$path, server_source:$source, server:$server}')
fi

# The manifest comes last. A run refuses to start without it.
(cd "$STATE" && sha256sum bin/tectonic target/debug/harness target/debug/eureka-detector catalog.db images/*.tar) \
    > "$STATE/SHA256SUMS"
jq -n --argjson model "$model" --arg eureka "$(git rev-parse HEAD 2>/dev/null || echo unknown)" \
    --arg beam "${BEAM_REV:-$(git -C lean-beam rev-parse HEAD)}" --arg lean "$lean" --arg rust "$RUST" \
    --arg elan "$ELAN" --arg tectonic "$TECTONIC" --arg image "$BEAM_IMAGE" \
    '{eureka:$eureka, lean_beam:$beam, lean:$lean, rust:$rust, elan:$elan, tectonic:$tectonic,
      lean_image:$image, model:$model}' > "$STATE/manifest.json.part"
mv "$STATE/manifest.json.part" "$STATE/manifest.json"
echo "Prepared $STATE"
