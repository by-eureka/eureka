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
