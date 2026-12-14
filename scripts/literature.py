#!/usr/bin/env python3
"""Find and read papers on arXiv, so a proof can build on known results and credit them.

    literature search QUERY... [--max N]
    literature fetch ARXIV_ID [--start N] [--chars N]

`search` prints the best arXiv matches for QUERY: the arXiv id, year,
categories, title, authors and abstract. A query with arXiv's field prefixes
(ti:, au:, abs:, cat:, all: and so on) is sent as written. Otherwise every
word must match.

`fetch` prints how to cite one paper and its abstract, then its full text from
the PDF, --chars characters at a time, when pdftotext is installed. The text is
kept under $HOME/.cache/literature, so reading on with --start downloads
nothing.

Cite every result taken from a paper with its authors, title, year and arXiv
id, and never present a published proof as your own. Both commands need HTTPS
access to export.arxiv.org and arxiv.org.
"""
import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET

API = 'https://export.arxiv.org/api/query'
PDF = 'https://arxiv.org/pdf/'
AGENT = 'eureka-literature/1'
ATOM, ARXIV = '{http://www.w3.org/2005/Atom}', '{http://arxiv.org/schemas/atom}'
ARXIV_ID = re.compile(r'(?:\d{4}\.\d{4,5}|[a-z-]+(?:\.[A-Z]{2})?/\d{7})(?:v\d+)?')
PREFIX = re.compile(r'^(?:arxiv:|https?://(?:export\.)?arxiv\.org/(?:abs|pdf)/)', re.IGNORECASE)
FIELD = re.compile(r'\b(?:ti|au|abs|co|jr|cat|rn|id|all):')
PDFTOTEXT = 'pdftotext'
RETRIES = 3
WAIT = 3                # seconds; arXiv asks clients to wait this long between requests
TIMEOUT = 60            # seconds for one request
CONVERT_TIMEOUT = 120   # seconds for pdftotext
CHARS = 20000           # characters of text printed at a time
AUTHORS = 6             # authors listed per search result


class Failure(Exception):
    """A request or conversion that did not work, reported without a traceback."""


def get(url):
    """The response body, retrying when arXiv is busy or the network drops."""
    request = urllib.request.Request(url, headers={'User-Agent': AGENT})
    attempt = 1
    while True:
        try:
            with urllib.request.urlopen(request, timeout=TIMEOUT) as response:
                return response.read()
        except urllib.error.HTTPError as error:
            if error.code not in (429, 500, 502, 503, 504) or attempt == RETRIES:
                raise Failure(f'arXiv answered {error.code} for {url}') from error
        except (urllib.error.URLError, TimeoutError) as error:
            if attempt == RETRIES:
                raise Failure(f'cannot reach arXiv: {error}') from error
        time.sleep(WAIT * attempt)
        attempt += 1


def text(node, path):
    found = node.find(path)
    return ' '.join(found.text.split()) if found is not None and found.text else ''


def entries(feed):
    """The papers in an arXiv API response."""
    try:
        root = ET.fromstring(feed)
    except ET.ParseError as error:
        raise Failure(f'arXiv sent an unreadable response: {error}') from error
    papers = []
    for entry in root.iter(f'{ATOM}entry'):
        primary = entry.find(f'{ARXIV}primary_category')
        categories = [category.get('term') for category in entry.iter(f'{ATOM}category')]
        if primary is not None and primary.get('term') in categories:
            categories.remove(primary.get('term'))
            categories.insert(0, primary.get('term'))
        papers.append({
            'id': text(entry, f'{ATOM}id').rsplit('/abs/', 1)[-1],
            'title': text(entry, f'{ATOM}title'),
            'authors': [text(author, f'{ATOM}name') for author in entry.iter(f'{ATOM}author')],
            'year': text(entry, f'{ATOM}published')[:4],
            'categories': categories,
            'abstract': text(entry, f'{ATOM}summary'),
            'journal': text(entry, f'{ARXIV}journal_ref'),
            'doi': text(entry, f'{ARXIV}doi'),
        })
    return papers


def citation(paper):
    return f'{", ".join(paper["authors"])}. {paper["title"]}. arXiv:{paper["id"]}, {paper["year"]}.'


def search(query, count):
    words = query if FIELD.search(query) else ' AND '.join(f'all:{word}' for word in query.split())
    url = API + '?' + urllib.parse.urlencode({'search_query': words, 'start': 0, 'max_results': count,
                                              'sortBy': 'relevance'})
    papers = entries(get(url))
    if not papers:
        print(f'No arXiv results for {query!r}. Try fewer or broader words.')
    for number, paper in enumerate(papers, 1):
        authors = paper['authors'][:AUTHORS] + (['et al.'] if len(paper['authors']) > AUTHORS else [])
        print(f'{number}. arXiv:{paper["id"]} ({paper["year"]}, {" ".join(paper["categories"])})\n'
              f'   {paper["title"]}\n   {", ".join(authors)}\n   {paper["abstract"]}\n')


def paper_id(value):
    """An arXiv id from an id, an `arXiv:` reference or an abstract or PDF link."""
    found = PREFIX.sub('', value.strip()).removesuffix('.pdf')
    if not ARXIV_ID.fullmatch(found):
        raise argparse.ArgumentTypeError(f'not an arXiv id: {value!r}')
    return found


def full_text(paper):
    """The paper's text from its PDF, or None without pdftotext."""
    cache = Path(os.environ.get('HOME') or '/tmp') / '.cache/literature'
    # Ids contain dots, so suffixes are appended rather than replaced.
    name = paper['id'].replace('/', '_')
    target = cache / f'{name}.txt'
    if target.is_file():
        return target.read_text(errors='replace')
    converter = shutil.which(PDFTOTEXT)
    if converter is None:
        return None
    cache.mkdir(parents=True, exist_ok=True)
    pdf = cache / f'{name}.pdf'
    pdf.write_bytes(get(PDF + paper['id']))
    partial = cache / f'{name}.part'
    try:
        result = subprocess.run([converter, '-enc', 'UTF-8', str(pdf), str(partial)],
                                capture_output=True, text=True, timeout=CONVERT_TIMEOUT)
    except subprocess.TimeoutExpired as error:
        raise Failure(f'pdftotext took longer than {CONVERT_TIMEOUT} seconds') from error
    finally:
        pdf.unlink()
    if result.returncode != 0:
        partial.unlink(missing_ok=True)
        raise Failure(f'pdftotext could not read the PDF: {result.stderr.strip()}')
    partial.replace(target)
    return target.read_text(errors='replace')


def fetch(identifier, start, chars):
    papers = entries(get(API + '?' + urllib.parse.urlencode({'id_list': identifier, 'max_results': 1})))
    if not papers:
        raise Failure(f'arXiv has no paper {identifier}')
    paper = papers[0]
    print(f'Cite as: {citation(paper)}')
    print(f'Categories: {", ".join(paper["categories"])}')
    for label, key in (('Journal', 'journal'), ('DOI', 'doi')):
        if paper[key]:
            print(f'{label}: {paper[key]}')
    print(f'\nAbstract: {paper["abstract"]}\n')
    body = full_text(paper)
    if body is None:
        print('The full text needs pdftotext (from poppler-utils), which is not installed here.')
        return
    end = min(start + chars, len(body))
    print(f'Text, characters {start}-{end} of {len(body)}:\n')
    print(body[start:end])
    if end < len(body):
        print(f'\n[Read on with: literature fetch {paper["id"]} --start {end}]')


def main(argv=None):
    parser = argparse.ArgumentParser(prog='literature', description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='command', required=True)
    find = commands.add_parser('search', help='find papers on arXiv')
    find.add_argument('query', nargs='+')
    find.add_argument('--max', type=int, default=10, choices=range(1, 51), metavar='1-50')
    read = commands.add_parser('fetch', help="print a paper's citation, abstract and text")
    read.add_argument('id', type=paper_id)
    read.add_argument('--start', type=int, default=0, help='first character of the text to print')
    read.add_argument('--chars', type=int, default=CHARS, help='characters of text to print')
    args = parser.parse_args(argv)
    try:
        if args.command == 'search':
            search(' '.join(args.query), args.max)
        else:
            fetch(args.id, max(args.start, 0), max(args.chars, 1))
    except Failure as error:
        print(f'literature: {error}', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
