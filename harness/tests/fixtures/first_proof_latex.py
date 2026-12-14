#!/usr/bin/env python3
"""A scripted pdflatex: `% pages: N` sets the page count, `\\undefinedcontrol` fails with
a LaTeX error, `% crash` fails without one and `% nopdf` writes no PDF. In the preamble,
a name starting with `absent` is a missing package and `\\brokenpreamble` an error."""
from pathlib import Path
import re
import sys

document = Path(sys.argv[-1]).read_text()
preamble = document.split('\\begin{document}', 1)[0]
absent = re.search(r'\b(absent\w*)', preamble)
if absent:
    print(f"! LaTeX Error: File `{absent.group(1)}.sty' not found.")
    sys.exit(1)
if '\\brokenpreamble' in preamble:
    print('! Undefined control sequence.\nl.3 \\brokenpreamble')
    sys.exit(1)
# Only the answer's last section, so the problem text cannot trigger a mode.
source = document.rsplit('\\section*{', 1)[-1]
if '\\undefinedcontrol' in source:
    print('This is pdfTeX.\n! Undefined control sequence.\nl.12 \\undefinedcontrol')
    sys.exit(1)
if '% crash' in source:
    print('Emergency stop.')
    sys.exit(1)
if '% nopdf' not in source:
    pages = re.search(r'% pages: (\d+)', source)
    count = pages.group(1) if pages else '1'
    print(f'Output written on answer.pdf ({count} page{"" if count == "1" else "s"}, 1024 bytes).')
