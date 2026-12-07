#!/bin/sh
# Only used on the child test process's PATH. State and mounts live under its tempdir.
set -eu
state=$SEARCH_DOCKER_STATE
startup_error=$(cat "$state/startup-error" 2>/dev/null || true)
case "$1" in
  run)
    shift
    while [ "$#" -gt 0 ]; do
      case "$1" in
        --name) echo "$2" > "$state/name"; shift ;;
        -v) case "$2" in *:/work:rw) echo "${2%:/work:rw}" > "$state/root";; esac; shift ;;
      esac
      shift
    done
    if [ -n "$startup_error" ]; then
      touch "$state/container"
      if [ "$startup_error" = run ]; then
        echo "fixture cannot start container" >&2
        exit 1
      fi
    fi ;;
  exec)
    name=$(cat "$state/name")
    while [ "$1" != "$name" ]; do shift; done
    shift
    case "$1" in
      /opt/lean/bin/lean-beam-mcp) exec python3 "$SEARCH_DOCKER_PEER" exec "$SEARCH_DOCKER_STATE/attempt/tapis" "$1";;
      mkdir)
        if [ "$startup_error" = home ]; then
          echo "fixture cannot create home" >&2
          exit 1
        fi ;;
      timeout) exit 0;;
      *) exit 2;;
    esac ;;
  rm)
    printf '%s\n' "$*" >> "$state/removals"
    cleanup_mode=$(cat "$state/cleanup-mode" 2>/dev/null || true)
    if [ -z "$startup_error" ] || { [ "$cleanup_mode" != immediate ] && [ "$3" != fixture-container ]; }; then
      echo "controller fixture could not stop the writer" >&2
      exit 1
    fi
    if [ "$cleanup_mode" = unavailable ]; then
      echo "fixture final prune returned an error" >&2
      exit 1
    fi
    rm "$state/container" ;;
  ps)
    printf '%s\n' "$*" >> "$state/pruned"
    if [ -f "$state/container" ]; then
      echo fixture-container
    fi ;;
  *) exit 2 ;;
esac
