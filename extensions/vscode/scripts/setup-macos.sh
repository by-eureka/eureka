#!/bin/bash
# Bootstrap the Linux verifier for a native macOS extension host.
set -euo pipefail
umask 077
storage=$1
instance=$2
shift 2
[[ $(uname -s) == Darwin && "$storage" == /* && "$instance" =~ ^eureka-[0-9a-f]{10}$ ]] || exit 1
export PATH="$PATH:/opt/homebrew/bin:/usr/local/bin"
command -v limactl >/dev/null || { echo 'Install Lima 2 with brew install lima, then rerun setup.' >&2; exit 1; }
runs="$storage/runs"
mkdir -p "$runs"
[[ ! -L "$runs" ]] || { echo 'Refusing a symlinked runs directory.' >&2; exit 1; }
if limactl list --format '{{.Name}}' | grep -Fxq "$instance"; then
  limactl start -y "$instance"
else
  limactl start -y --name="$instance" --vm-type=vz --mount-type=virtiofs --containerd=none \
    --cpus=4 --memory=6 --mount-only "$runs:w" \
    --set '.portForwards = [{"guestPortRange":[1,65535],"ignore":true}]' template:ubuntu-24.04
fi
guest=(limactl shell --workdir=/ "$instance" --)
# Lima 2.0 writes spaces literally in cloud-init fstab entries (e.g. Application Support).
if ! "${guest[@]}" mountpoint -q "$runs"; then
  "${guest[@]}" sudo python3 - "$runs" <<'PYTHON'
from pathlib import Path
import subprocess
import sys
target = sys.argv[1]
table = Path("/etc/fstab")
lines = table.read_text().splitlines(keepends=True)
prefix = "mount0\t" + target + "\tvirtiofs\t"
for index, line in enumerate(lines):
    if line.startswith(prefix):
        escaped = target.replace("\\", r"\134").replace(" ", r"\040").replace("\t", r"\011")
        lines[index] = line.replace(prefix, "mount0\t" + escaped + "\tvirtiofs\t", 1)
        table.write_text("".join(lines))
        break
Path(target).mkdir(parents=True, exist_ok=True)
subprocess.run(["mount", "--", target], check=True)
PYTHON
fi
"${guest[@]}" mountpoint -q "$runs"
"${guest[@]}" sudo install -d -m 0700 -o "$("${guest[@]}" id -u)" /var/lib/eureka-vscode
installer="$(dirname "$0")/setup-linux.sh"
# If Docker group membership just changed, start a fresh group session without rebooting the VM.
if "${guest[@]}" /bin/bash -s -- "$@" --allow-system < "$installer"; then
  exit 0
else
  status=$?
  [[ "$status" == 23 ]] || exit "$status"
fi
# Lima reuses a multiplexed SSH connection. Reconnect so setup and future runs see the new groups.
limactl shell --reconnect --workdir=/ "$instance" -- true
"${guest[@]}" /bin/bash -s -- "$@" --allow-system < "$installer"
