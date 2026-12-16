#!/bin/bash
# Runs on a GPU box via SSM: downloads HF_REPO to the NVMe and pulls the SGLang image. Idempotent. Logs to /var/log/fp-setup.log.
set -euo pipefail
REPO=${1:?usage: setup_model.sh HF_REPO}
exec >>/var/log/fp-setup.log 2>&1
echo "== $(date -u) setup start"
NV=/opt/dlami/nvme
mountpoint -q "$NV" || { echo "no nvme mount at $NV"; lsblk; exit 2; }
df -h "$NV"
mkdir -p "$NV/models" "$NV/hf-cache" "$NV/docker"
# Docker data root on NVMe (images are tens of GB)
if ! grep -q '"data-root"' /etc/docker/daemon.json 2>/dev/null; then
  python3 - <<'PY'
import json,os
p='/etc/docker/daemon.json'
d=json.load(open(p)) if os.path.exists(p) else {}
d['data-root']='/opt/dlami/nvme/docker'
json.dump(d,open(p,'w'),indent=2)
PY
  systemctl restart docker
fi
docker info --format '{{.DockerRootDir}} {{.Runtimes}}' || true
# HF CLI in an isolated venv
if [ ! -x /opt/hfenv/bin/hf ]; then
  python3 -m venv /opt/hfenv
  /opt/hfenv/bin/pip install -q -U "huggingface_hub[hf_xet]" hf_transfer
fi
# Pull the image and the weights in parallel
( docker pull lmsysorg/sglang:latest > /var/log/fp-pull.log 2>&1; echo "pull exit $?" >> /var/log/fp-pull.log ) &
export HF_HOME="$NV/hf-cache" HF_XET_HIGH_PERFORMANCE=1
/opt/hfenv/bin/hf download "$REPO" --local-dir "$NV/models/$(basename "$REPO")" --max-workers 32 > /var/log/fp-dl.log 2>&1
echo "download exit $?"
wait
du -sh "$NV/models/$(basename "$REPO")"
echo "== $(date -u) setup done"
