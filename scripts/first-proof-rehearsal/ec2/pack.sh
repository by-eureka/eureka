#!/bin/bash
# Pack the Eureka working tree as a First Proof submission: the repository with the
# container's Dockerfile and hardware.json at its root, as First Proof builds it.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
REPO=$HOME/work/collab/eureka OUT=$HERE/submission
rm -rf "$OUT" && mkdir -p "$OUT"
cd "$REPO"
git ls-files -co --exclude-standard -z | tr '\0' '\n' | grep -v '^lean-beam$' > "$HERE/.files"
rsync -a --files-from="$HERE/.files" ./ "$OUT/"
(cd lean-beam && git ls-files skills > "$HERE/.beam-files" && rsync -a --files-from="$HERE/.beam-files" ./ "$OUT/lean-beam/")
rm -f "$HERE/.files" "$HERE/.beam-files"
cp harness/deploy/first-proof.Dockerfile "$OUT/Dockerfile"
cp harness/deploy/first-proof-hardware.json "$OUT/hardware.json"
echo "$(git rev-parse HEAD)$([ -z "$(git status --porcelain)" ] || echo -dirty)" > "$OUT/COMMIT"
COPYFILE_DISABLE=1 tar --no-xattrs --no-mac-metadata -czf "$HERE/code.tar.gz" -C "$OUT" .
