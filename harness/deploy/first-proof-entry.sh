#!/bin/sh
# Answer /data/input/input.json into /data/output inside the First Proof container.
# The budget leaves time before First Proof's 24-hour timeout.
set -eu
# HARNESS_FLAGS holds extra harness flags, split on spaces. An empty EFFORT sends
# no reasoning effort on the chat wire, for servers that reject the field.
# shellcheck disable=SC2086
exec python3 /opt/eureka/scripts/first-proof.py /data/input/input.json /data/output \
  --work /var/tmp/eureka --harness /usr/local/bin/eureka-harness --packages /project/.lake/packages \
  --budget-hours "${BUDGET_HOURS:-23.5}" --parallel "${PARALLEL:-3}" --leads "${LEADS:-2}" \
  --referees "${REFEREES:-2}" --referee-models "${REFEREE_MODELS:-}" --rounds "${ROUNDS:-8}" \
  -- --sandbox local --sandbox-user 1001:1001 --wire-api "${WIRE_API:-chat}" --effort "${EFFORT-high}" \
  ${HARNESS_FLAGS:-}
