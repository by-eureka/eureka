#!/bin/sh
# Local project I/O for agent tests. Accept only the operations the fixture needs.
set -eu
state=$2
case "$1" in
    create) mkdir -p "$state"; printf '%s\n' "$3" > "$state/root"; echo test-pod ;;
    read) cat -- "$(cat "$state/root")/$3" ;;
    write) cat > "$(cat "$state/root")/$3" ;;
    *) exit 1 ;;
esac
