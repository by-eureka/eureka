#!/bin/sh
# Local project I/O for agent tests. Accept only the operations the fixture needs.
set -eu
state=$2
case "$1" in
    create) mkdir -p "$state"; printf '%s\n' "$3" > "$state/root"; echo test-pod ;;
    delete) rm -f -- "$state/root" ;;
    read) cat -- "$(cat "$state/root")/$3" ;;
    write)
        # A lost acknowledgement can follow a successful write. Script the failed
        # response separately from the filesystem so tests can check restoration.
        if [ -f "$state/reject-writes" ] && [ "$(cat "$state/reject-writes")" = "$3" ]; then
            echo 'fixture write rejected' >&2; exit 1
        fi
        cat > "$(cat "$state/root")/$3"
        if [ -f "$state/lose-ack" ] && [ "$(cat "$state/lose-ack")" = "$3" ]; then
            mv "$state/lose-ack" "$state/lost-ack"
            if [ -f "$state/reject-restore" ]; then mv "$state/reject-restore" "$state/reject-writes"; fi
            echo 'fixture acknowledgement lost' >&2; exit 1
        fi ;;
    exec)
        # Provide a predictable command verdict without starting a shell.
        printf 'fixture command output\n'
        printf 'fixture command diagnostic\n' >&2
        exit 9 ;;
    *) exit 1 ;;
esac
