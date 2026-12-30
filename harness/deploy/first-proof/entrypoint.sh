#!/bin/sh
set -eu
# Read the organizer's single credential before creating any worker processes.
(umask 077 && printf '%s' "${API_KEY:?Supply API_KEY in secrets.env}" > /run/first-proof.key)
unset API_KEY
# Leave time for Docker to return results even if an external tool stalls.
exec timeout --kill-after=60s 86100s harness swarm first-proof
