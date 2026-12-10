#!/bin/sh
set -eu
case "${0##*/}" in
    elan)
        test "$1" = which && test "$2" = lake
        printf '%s\n' "$ELAN_TOOLCHAIN" > resolved-toolchain
        [ ! -f resolve-error ] || { cat resolve-error >&2; exit 1; }
        printf '%s/lake\n' "${0%/*}" ;;
    lean)
        test "$1" = --version
        cat "${0%/*}/version"
        test ! -e "${0%/*}/version-error" ;;
    *) exit 2 ;;
esac
