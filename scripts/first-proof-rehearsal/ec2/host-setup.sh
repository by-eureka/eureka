#!/bin/bash
# EC2 user data for the First Proof dress rehearsal (Ubuntu 24.04, r7i.2xlarge).
# Installs what First Proof's run.sh installs (docker.io), plus the pieces our
# rehearsal needs: the AWS CLI for S3 transfer and a timer that keeps a
# short-term Bedrock key fresh at /run/eureka/model-key (root only, mode 0600).
# The instance powers off (and terminates) after 36 hours whatever happens.
set -eux
shutdown -h +2160 "First Proof rehearsal: 36-hour limit"
apt-get update -qq
apt-get install -y -qq docker.io python3-botocore jq > /dev/null
snap install aws-cli --classic
install -d -m 0700 /run/eureka /opt/eureka-rehearsal
cat > /opt/eureka-rehearsal/bedrock_token.py <<'PY'
#!/usr/bin/env python3
"""Mint a short-term Amazon Bedrock API key from the current AWS credentials.

    bedrock_token.py OUTPUT [--hours H]

Writes the key to OUTPUT (mode 0600) through a temporary file, so readers never
see a partial key. The key is valid for H hours (at most 12) or until the
credentials expire, whichever is first. It is never printed.
"""
import argparse
import base64
import os
from pathlib import Path

import botocore.session
from botocore.auth import SigV4QueryAuth
from botocore.awsrequest import AWSRequest

parser = argparse.ArgumentParser()
parser.add_argument('output', type=Path)
parser.add_argument('--hours', type=float, default=12)
parser.add_argument('--region', default='us-west-2')
args = parser.parse_args()
credentials = botocore.session.get_session().get_credentials().get_frozen_credentials()
request = AWSRequest(method='POST', url='https://bedrock.amazonaws.com/',
                     headers={'host': 'bedrock.amazonaws.com'}, params={'Action': 'CallWithBearerToken'})
SigV4QueryAuth(credentials, 'bedrock', args.region, expires=int(min(args.hours, 12) * 3600)).add_auth(request)
url = request.url.replace('https://', '') + '&Version=1'
key = 'bedrock-api-key-' + base64.b64encode(url.encode()).decode()
temporary = args.output.with_name(args.output.name + '.tmp')
fd = os.open(temporary, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
with os.fdopen(fd, 'w') as file:
    file.write(key + '\n')
temporary.replace(args.output)
PY
cat > /etc/systemd/system/eureka-model-key.service <<'UNIT'
[Unit]
Description=Refresh the short-term Bedrock key for the First Proof rehearsal
[Service]
Type=oneshot
ExecStart=/usr/bin/python3 -I /opt/eureka-rehearsal/bedrock_token.py /run/eureka/model-key --hours 12
UNIT
cat > /etc/systemd/system/eureka-model-key.timer <<'UNIT'
[Unit]
Description=Refresh the short-term Bedrock key every 10 minutes
[Timer]
OnBootSec=30s
OnUnitActiveSec=10min
[Install]
WantedBy=timers.target
UNIT
systemctl daemon-reload
systemctl enable --now eureka-model-key.timer
touch /var/lib/cloud/instance/rehearsal-ready
