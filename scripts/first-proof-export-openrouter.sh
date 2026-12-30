#!/usr/bin/env bash
# Write the repository that First Proof builds: Dockerfile, hardware.json and README.md at the root, this commit under src/.
#
#   scripts/first-proof-export.sh PROVIDER OUT
#
# PROVIDER is the OpenRouter host that serves the model, for example deepinfra/fp8. OUT must not exist yet.
set -euo pipefail
[ $# -eq 2 ] || { sed -n '4p' "$0" | sed 's/^#  *//' >&2; exit 2; }
provider=$1 out=$2
[[ $provider =~ ^[[:alnum:]_./,+-]+$ ]] || { echo "invalid provider" >&2; exit 2; }
cd "$(dirname "$0")/.."
[ -z "$(git status --porcelain)" ] || { echo "commit your changes first" >&2; exit 1; }
mkdir -- "$out"
mkdir -- "$out/src"
git archive HEAD | tar -x -C "$out/src"
deploy=$out/src/harness/deploy
mv -- "$deploy/first-proof-hardware.json" "$out/hardware.json"
sed "s|\`PROVIDER\`|\`$provider\`|; s|](docs/|](src/docs/|" "$deploy/first-proof-README.md" > "$out/README.md"
# What the build copies from the context now lies one directory deeper.
awk '/^COPY / && !/ --from=/ { for (i = 2; i < NF; i++) if ($i !~ /^--/) $i = $i == "." ? "src" : "src/" $i }
     /^ENV STATE=/ { $0 = $0 " PROVIDER='"$provider"'" } 1' "$deploy/first-proof.Dockerfile" |
    sed '/^# From this repository/,/^# See docs/c\# See src/docs/first-proof.md for the settings and for what replaces Docker, Bubblewrap and' > "$out/Dockerfile"
sed 's|^!|!src/|' "$out/src/.dockerignore" > "$out/.dockerignore"
rm -- "$deploy/first-proof-README.md" "$deploy/first-proof.Dockerfile" "$out/src/.dockerignore"
echo "wrote $(git rev-parse --short HEAD) to $out"
