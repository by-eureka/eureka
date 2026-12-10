#!/usr/bin/env python3
"""A scripted pdflatex: `% pages: N` sets the page count, `\\undefinedcontrol` fails, `% nopdf` writes no PDF."""
from pathlib import Path
import re
import sys

# Only the answer's last section, so the problem text cannot trigger a mode.
source = Path(sys.argv[-1]).read_text().rsplit('\\section*{', 1)[-1]
if '\\undefinedcontrol' in source:
    print('! Undefined control sequence.\nl.12 \\undefinedcontrol')
    sys.exit(1)
if '% nopdf' not in source:
    pages = re.search(r'% pages: (\d+)', source)
    count = pages.group(1) if pages else '1'
    print(f'Output written on answer.pdf ({count} page{"" if count == "1" else "s"}, 1024 bytes).')
