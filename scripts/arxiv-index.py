#!/usr/bin/env python3
"""Build a search index of the mathematical papers on arXiv from a dump of its metadata.

    curl -fL URL | arxiv-index.py [--sha256 HEX] --output arxiv.db

The dump has one JSON object per line, as on https://www.kaggle.com/datasets/Cornell-University/arxiv. firstproof-ask.py
searches the index, because arXiv's own search is often busy for minutes. SQLite needs its FTS5 module.
"""
import argparse
from datetime import datetime
import hashlib
import json
from pathlib import Path
import sqlite3
import sys

FIELDS = ('math', 'stat.', 'nlin.', 'hep-th', 'cs.CC', 'cs.CG', 'cs.DM', 'cs.DS', 'cs.FL', 'cs.GT', 'cs.IT', 'cs.LO', 'cs.NA')


def rows(lines, digest):
    for line in lines:
        digest.update(line)
        paper = json.loads(line)
        if any(field.startswith(FIELDS) for field in paper['categories'].split()):
            # One date per version, so that a search can stop at a day.
            dates = [datetime.strptime(v['created'], '%a, %d %b %Y %H:%M:%S %Z').strftime('%Y%m%d') for v in paper['versions']]
            yield (*(' '.join(paper[key].split()) for key in ('title', 'authors', 'abstract')), paper['id'], ' '.join(dates))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--sha256')
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    part, digest = args.output.with_name(f'.{args.output.name}.part'), hashlib.sha256()
    part.unlink(missing_ok=True)
    base = sqlite3.connect(part)
    base.executescript('''PRAGMA journal_mode = OFF; PRAGMA synchronous = OFF;
        CREATE VIRTUAL TABLE papers USING fts5(title, authors, abstract, number UNINDEXED, dates UNINDEXED,
                                               tokenize = 'porter unicode61 remove_diacritics 2');''')
    base.executemany('INSERT INTO papers VALUES (?, ?, ?, ?, ?)', rows(sys.stdin.buffer, digest))
    base.execute("INSERT INTO papers(papers) VALUES ('optimize')")
    base.commit()
    count = base.execute('SELECT count(*) FROM papers').fetchone()[0]
    base.close()
    if not count or args.sha256 not in (None, digest.hexdigest()):
        part.unlink()
        sys.exit(f'{count} papers in the dump with the checksum {digest.hexdigest()}')
    part.replace(args.output)
    print(f'{count} papers in {args.output}')


if __name__ == '__main__':
    main()
