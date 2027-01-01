#!/bin/sh
set -eu
operation="$(basename "$0").$1"
cd "$(dirname "$0")"
printf '%s\n' "$@" > "$operation.args"
if [ -e "$operation.fail" ]; then echo "fixture refused $operation" >&2; exit 1; fi
cat "$operation.out"
