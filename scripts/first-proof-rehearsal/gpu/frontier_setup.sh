#!/bin/bash
# Frontier rehearsal box (CPU only): Bedrock key refresher as a systemd service, jq, and the rehearsal runner.
set -euo pipefail
BUCKET=$1
exec >>/var/log/fp-frontier-setup.log 2>&1
echo "== $(date -u) setup start"
install -d -m 700 /root/sgl /opt/eureka-rehearsal
command -v jq >/dev/null || { DEBIAN_FRONTEND=noninteractive apt-get -qq update; DEBIAN_FRONTEND=noninteractive apt-get -qq install -y jq >/dev/null; }
[ -x /opt/bkenv/bin/python ] || python3 -m venv /opt/bkenv
/opt/bkenv/bin/pip install -q -U aws-bedrock-token-generator boto3
aws s3 cp "s3://$BUCKET/code/gpu/bedrock_key_refresh.py" /opt/bkenv/bedrock_key_refresh.py --region us-west-2 --only-show-errors
aws s3 cp "s3://$BUCKET/code/gpu/compete-r5.sh" /opt/eureka-rehearsal/compete-r5.sh --region us-west-2 --only-show-errors
chmod 755 /opt/eureka-rehearsal/compete-r5.sh
cat > /etc/systemd/system/bedrock-key.service <<UNIT
[Unit]
Description=Short-term Bedrock API key for the First Proof rehearsal (from the instance role)
After=network-online.target
[Service]
ExecStart=/opt/bkenv/bin/python -I /opt/bkenv/bedrock_key_refresh.py
Restart=always
RestartSec=30
[Install]
WantedBy=multi-user.target
UNIT
systemctl daemon-reload
systemctl enable --now bedrock-key
for i in $(seq 1 30); do [ -s /root/sgl/key ] && break; sleep 2; done
ls -l /root/sgl/key | awk '{print $1, $3, $5}'
echo "== $(date -u) setup done"
