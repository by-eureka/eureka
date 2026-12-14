#!/usr/bin/env python3
"""A scripted pdftotext: `pdftotext -enc UTF-8 IN.pdf OUT.txt`. The fixture PDF's text
after its first line is the paper's text. `% broken` fails, and `% slow` waits."""
from pathlib import Path
import sys
import time

source, target = sys.argv[-2:]
content = Path(source).read_text()
if '% broken' in content:
    print('Syntax Error: Couldn\'t find trailer dictionary', file=sys.stderr)
    sys.exit(1)
if '% slow' in content:
    time.sleep(30)
Path(target).write_text(content.split('\n', 1)[1])
