#!/bin/sh
set -eu
# Read both credentials before creating any worker processes.
(umask 077 && printf '%s' "${API_KEY:?Supply API_KEY in secrets.env}" > /run/first-proof.key)
(umask 077 && printf '%s' "${AWS_BEARER_TOKEN_BEDROCK:?Supply the Bedrock review key in secrets.env}" > /run/first-proof-bedrock.key)
unset API_KEY AWS_BEARER_TOKEN_BEDROCK
# Leave time for Docker to return results even if an external tool stalls.
exec timeout --kill-after=60s 86100s harness swarm first-proof
