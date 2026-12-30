#!/usr/bin/env bash
# Prepare a new dev snapshot from the matching Mathlib packages, without changing them.
set -euo pipefail
source "$(dirname "$0")/env.sh"
need_harness
dest=$(realpath -m -- "${1:?usage: scripts/setup-tauceti.sh NEW_DIRECTORY}")
[[ ! -e $dest ]] || { echo "$dest already exists" >&2; exit 1; }
PACKAGES=$(realpath -e -- "$PACKAGES")
[[ $dest != "$PACKAGES/"* ]] || { echo "Choose a directory outside $PACKAGES" >&2; exit 1; }
manifest="$ROOT/examples/tauceti/lake-manifest.json"
while read -r name rev; do
    [[ $(git -C "$PACKAGES/$name" rev-parse HEAD) == "$rev" ]] ||
        { echo "Expected $name at $rev in $PACKAGES" >&2; exit 1; }
done < <(jq -r '.packages[] | select(.name != "TauCeti") | [.name, .rev] | @tsv' "$manifest")

mkdir -p "$(dirname "$dest")"
stage=$(mktemp -d "$dest.staging.XXXXXX")
echo "Staging in $stage"
mkdir "$stage/snapshot" "$stage/.lake"
tau="$stage/TauCeti"
url=$(jq -er '.packages[] | select(.name == "TauCeti").url' "$manifest")
rev=$(jq -er '.packages[] | select(.name == "TauCeti").rev' "$manifest")
git init --quiet "$tau"
git -C "$tau" remote add origin "$url"
git -C "$tau" fetch --depth 1 origin "$rev"
git -C "$tau" checkout --quiet --detach "$rev"
cmp "$tau/lean-toolchain" "$ROOT/examples/core/lean-toolchain"
mkdir "$tau/.lake"
cp -a --reflink=auto "$PACKAGES/." "$tau/.lake/packages"
(
    cd "$tau"
    export LAKE_CACHE_DIR="$tau/.lake/cache"
    RUNNER_TEMP="$stage" GITHUB_ENV=/dev/null LAKE_CACHE_MAX_REVS=1 bash scripts/lake-cache-get.sh .
    LAKE_ARTIFACT_CACHE=true LAKE_RESTORE_ARTIFACTS=true lake build TauCeti --no-build --fail-fast
)

mv "$tau/.lake/cache" "$stage/cache"
mv "$tau/.lake/packages" "$stage/.lake/packages"
mv "$tau" "$stage/.lake/packages/"
cp "$manifest" "$ROOT/examples/tauceti/lakefile.toml" "$ROOT/examples/core/lean-toolchain" "$stage/"
(cd "$stage" && lake env lean --stdin <<'LEAN'
import Mathlib
import TauCeti.Algebra.AddCircle
#check AddCircle.zsmul_coe_eq_zero
LEAN
)
mv "$stage/.lake/packages" "$stage/snapshot/packages"
"$HARNESS" swarm index --source "$stage/snapshot/packages/mathlib/Mathlib" \
    --source "$stage/snapshot/packages/TauCeti/TauCeti" --exclude FirstProof --exclude 1stProof \
    --output "$stage/snapshot/library.db"
mv -nT "$stage/snapshot" "$dest"
[[ ! -d $stage/snapshot ]] || { echo "$dest already exists" >&2; exit 1; }
rm -r -- "$stage" </dev/null
echo "Prepared $dest/packages and $dest/library.db"
