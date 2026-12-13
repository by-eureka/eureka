#!/bin/sh
set -eu
op=$1
state=$2
shift 2
case "$op" in
create)
    mkdir -p "$state"
    printf '%s\n' "$@" > "$state/create-args"
    test -d "$1" || { echo 'project missing' >&2; exit 1; }
    touch "$state/pod.json"
    cat "$1/startup-reply"
    ;;
exec) printf '%s\n' "$@"; cat ;;
write) cat > "$state/$1" ;;
read)
    if test "$1" = failed-transfer; then exec cat "$state/$1" >&2; fi
    exec cat "$state/$1"
    ;;
delete)
    printf 'delete\n' >> "$state/delete-calls"
    if test -e "$state/busy"; then echo 'still running' >&2; exit 1; fi
    test ! -e "$state/deleted"
    touch "$state/deleted"
    ;;
esac
