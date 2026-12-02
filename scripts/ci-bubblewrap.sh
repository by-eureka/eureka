#!/usr/bin/env bash
# CI-only permission for the verifier binary on Ubuntu's disposable runners.
# Never called by the extension or runtime installer; no global sysctl changes.
set -euo pipefail
[[ ${GITHUB_ACTIONS:-} = true ]] || { echo 'This helper is only for GitHub Actions runners.' >&2; exit 1; }
if [[ -x /usr/sbin/apparmor_parser && -e /sys/kernel/security/apparmor ]]; then
  profile=$(mktemp)
  trap 'rm -f "$profile"' EXIT
  cat > "$profile" <<'POLICY'
abi <abi/4.0>,
include <tunables/global>
profile eureka-ci-bwrap /usr/bin/bwrap flags=(unconfined) {
  userns,
}
POLICY
  sudo /usr/sbin/apparmor_parser -r "$profile"
fi
