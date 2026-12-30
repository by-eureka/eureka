#!/usr/bin/env bash
# Build the harness, optionally with the offline detector alongside it.
set -euo pipefail
source "$(dirname "$0")/env.sh"
cd "$ROOT"
if (( $# > 1 )) || [[ $# == 1 && $1 != --detector ]]; then
    echo "usage: scripts/build.sh [--detector]" >&2
    exit 2
fi
cargo build --locked --manifest-path harness/Cargo.toml
if [[ ${1:-} == --detector ]]; then
    cargo build --locked --manifest-path detector/Cargo.toml --target-dir "${CARGO_TARGET_DIR:-$ROOT/harness/target}"
fi
