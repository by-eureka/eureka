#!/usr/bin/env bash
# Build a precompiled Docker runtime. Publication belongs to runtime-images.yml.
set -euo pipefail
cd "$(dirname "$0")/.."
profile=${1:-core}
[[ "$profile" = core || "$profile" = mathlib ]] || { echo 'Choose core or mathlib.' >&2; exit 1; }
image=${IMAGE:-eureka-runtime:dev-$profile}
beam_revision=$(git rev-parse HEAD:lean-beam)
revision=$(git rev-parse HEAD)
docker build --target "$profile" --build-arg "BEAM_REV=$beam_revision" --build-arg "EUREKA_REVISION=$revision" \
  -f harness/deploy/runtime.Dockerfile -t "$image" .
echo "Built $image. In Eureka setup choose Use an existing runtime image."
