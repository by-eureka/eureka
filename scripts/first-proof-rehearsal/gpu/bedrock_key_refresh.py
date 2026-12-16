"""Keep /root/sgl/key filled with a short-term Bedrock API key minted from this instance's role.

The harness rereads its key file before every request, so a key replaced here keeps a long run going.
Keys last at most 12h and never outlive the role session, so this refreshes every 20 minutes.
The key is never printed.
"""
import datetime
import os
import time

from aws_bedrock_token_generator import provide_token

OUT = '/root/sgl/key'


def stamp():
    return time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime())


while True:
    try:
        token = provide_token(region='us-west-2', expiry=datetime.timedelta(hours=12))
        tmp = OUT + '.tmp'
        fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
        os.write(fd, token.encode())
        os.close(fd)
        os.replace(tmp, OUT)
        print(stamp(), 'key refreshed', flush=True)
        pause = 1200
    except Exception as error:  # keep the old key and retry soon
        print(stamp(), 'refresh failed:', type(error).__name__, flush=True)
        pause = 60
    time.sleep(pause)
