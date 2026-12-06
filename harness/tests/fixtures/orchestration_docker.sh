#!/bin/sh
# Only used on the child test process's PATH. State and mounts live under its tempdir.
set -eu
case "$1" in
  run)
    shift
    while [ "$#" -gt 0 ]; do
      case "$1" in
        --name) echo "$2" > "$SEARCH_DOCKER_STATE/name"; shift ;;
        -v) case "$2" in *:/work:rw) echo "${2%:/work:rw}" > "$SEARCH_DOCKER_STATE/root";; esac; shift ;;
      esac
      shift
    done ;;
  exec)
    name=$(cat "$SEARCH_DOCKER_STATE/name")
    while [ "$1" != "$name" ]; do shift; done
    shift
    case "$1" in
      /opt/lean/bin/lean-beam-mcp) exec python3 "$SEARCH_DOCKER_PEER" exec "$SEARCH_DOCKER_STATE/attempt/tapis" "$1";;
      mkdir|timeout) exit 0;;
      *) exit 2;;
    esac ;;
  rm) echo "controller fixture could not stop the writer" >&2; exit 1 ;;
  ps) echo ps >> "$SEARCH_DOCKER_STATE/pruned" ;;
  *) exit 2 ;;
esac
