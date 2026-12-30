"""Search arXiv and read the TeX source of a paper. firstproof-ask.py quotes theorems from it."""
import fcntl
import gzip
import hashlib
import http.client
import io
import json
import os
from pathlib import Path
import re
import sqlite3
import tarfile
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ElementTree

SITE = 'https://export.arxiv.org'
PAUSE = 3  # seconds between two requests, as arXiv asks of every client
TRIES, LONGEST_WAIT = 6, 60
NAMED = 10  # papers to look up by their numbers in one text
LARGEST, LONGEST = 40 << 20, 400_000  # bytes to download or unpack, characters of a paper to read
COMMON = set('a an and are as at by for from in into is its of on or over the to under via with'.split())
ATOM = '{http://www.w3.org/2005/Atom}'
NUMBER = re.compile(r'(?<![\w.])(?:\d\d(?:0[1-9]|1[0-2])\.\d{4,5}|[a-z-]+(?:\.[A-Z]{2})?/\d{7})(?!\d)')
MACRO = re.compile(r'\\(?:(?:re)?newcommand|providecommand|DeclareMathOperator)\*?\s*\{?\s*(\\[A-Za-z]+)|\\def\s*(\\[A-Za-z]+)')


class Unreachable(Exception):
    pass


class Arxiv:
    """Every answer is kept under CACHE, so that a resumed run asks for nothing twice. All callers on this machine share
    one connection and wait together when arXiv is busy. SECONDS after the start every further request fails at once.
    Searches use INDEX, see arxiv-index.py. Without it they ask arXiv, which takes longer and finds less."""

    def __init__(self, cache, before='', seconds=float('inf'), index=None):
        self.cache, self.before, self.index = Path(cache), before, index
        self.turn, self.wait, self.until = threading.Lock(), PAUSE, time.monotonic() + seconds
        # Whoever holds the lock may ask. The file's time says from when on.
        self.shared = Path(tempfile.gettempdir()) / f'arxiv-{os.getuid()}.lock'

    def get(self, address):
        """The body, or nothing if arXiv does not have it."""
        for _ in range(TRIES):
            with self.turn, open(self.shared, 'a') as shared:
                fcntl.flock(shared, fcntl.LOCK_EX)
                pause = min(max(0.0, os.fstat(shared.fileno()).st_mtime - time.time()), LONGEST_WAIT)
                if time.monotonic() + pause >= self.until:
                    break
                time.sleep(pause)
                try:
                    with urllib.request.urlopen(SITE + address, timeout=60) as reply:
                        body = reply.read(LARGEST + 1)
                    self.wait = PAUSE
                    return body if len(body) <= LARGEST else b''
                except urllib.error.HTTPError as error:
                    if error.code in (400, 403, 404):
                        return b''
                    self.wait = min(self.wait * 2, LONGEST_WAIT)
                except (OSError, http.client.HTTPException):
                    self.wait = min(self.wait * 2, LONGEST_WAIT)
                finally:
                    os.utime(self.shared, (time.time() + self.wait,) * 2)
        raise Unreachable

    def kept(self, name, make, otherwise):
        path = self.cache / name
        if not path.exists():
            try:
                value = make()
            except Unreachable:
                return otherwise
            path.parent.mkdir(parents=True, exist_ok=True)
            part = path.with_name(f'.{path.name}.{threading.get_ident()}')
            part.write_text(json.dumps(value))
            part.replace(path)
        return json.loads(path.read_text())

    def search(self, query, count):
        """The most relevant papers for a few words: number with version, date, title, authors and abstract.
        For arXiv numbers, these papers."""
        named = self.named(query)
        if named:
            return named
        words = [word for word in re.findall(r'"[^"]+"|[^\W_]+', query.lower()) if word not in COMMON]
        if not words:
            return []
        if self.index:
            return self.indexed(words, count)
        asked = ' AND '.join(f'all:{word}' for word in words[:3])
        limited = f'({asked}) AND submittedDate:[199001010000 TO {self.before}2359]' if self.before else asked
        name = f'search/{hashlib.sha256(limited.encode()).hexdigest()[:16]}.json'
        return self.kept(name, lambda: self.entries(self.get('/api/query?' + urllib.parse.urlencode(
            {'search_query': limited, 'max_results': count, 'sortBy': 'relevance'}))), [])

    def named(self, text):
        """The papers whose arXiv numbers stand in the text."""
        numbers = [*dict.fromkeys(NUMBER.findall(text))][:NAMED]
        if not numbers:
            return []
        papers = self.select(f"number IN ({', '.join('?' * len(numbers))})", numbers) if self.index else []
        rest = [number for number in numbers if not any(re.fullmatch(re.escape(number) + r'v\d+', p['id']) for p in papers)]
        if rest:
            name = f"named/{hashlib.sha256(' '.join([self.before, *rest]).encode()).hexdigest()[:16]}.json"
            papers += self.kept(name, lambda: self.entries(self.get('/api/query?' + urllib.parse.urlencode(
                {'id_list': ','.join(rest), 'max_results': len(rest)}))), [])
        return [paper for paper in papers if not self.before or paper['date'].replace('-', '') <= self.before]

    def indexed(self, words, count):
        """Papers rank higher the more of the words they have and the rarer these are, above all in title and authors."""
        return self.select('papers MATCH ? AND substr(dates, 1, 8) <= ? ORDER BY bm25(papers, 4, 3, 1) LIMIT ?',
                           (' OR '.join(word if word[0] == '"' else f'"{word}"' for word in words),
                            self.before or '99999999', count))

    def select(self, condition, values):
        base = sqlite3.connect(f'{self.index.resolve().as_uri()}?mode=ro', uri=True)
        try:
            found = base.execute('SELECT number, dates, title, abstract, authors FROM papers WHERE ' + condition,
                                 values).fetchall()
        finally:
            base.close()
        papers = []
        for number, dates, title, abstract, authors in found:
            version = sum(date <= (self.before or '99999999') for date in dates.split())
            papers.append({'id': f'{number}v{version}', 'date': f'{dates[:4]}-{dates[4:6]}-{dates[6:8]}', 'title': title,
                           'abstract': abstract, 'authors': authors})
        return papers

    def entries(self, body):
        try:
            found = ElementTree.fromstring(body).findall(ATOM + 'entry')
        except ElementTree.ParseError:
            return []
        papers = []
        for entry in found:
            def text(tag):
                return ' '.join((entry.findtext(ATOM + tag) or '').split())
            number = re.search(r'/abs/([\w.\-/]+?)(v\d+)?$', text('id'))
            if not number:
                continue
            day = text('published')[:10].replace('-', '')
            if self.before and (not re.fullmatch(r'\d{8}', day) or day > self.before):
                continue
            # A later version may already hold what the date is meant to keep out.
            late = self.before and text('updated')[:10].replace('-', '') > self.before
            papers.append({'id': number[1] + ('v1' if late else number[2] or ''), 'date': text('published')[:10],
                           'title': text('title'), 'abstract': text('summary'),
                           'authors': ', '.join(' '.join((a.findtext(ATOM + 'name') or '').split())
                                                for a in entry.findall(ATOM + 'author'))})
        return papers

    def source(self, number):
        """The TeX of the paper without its comments, or an empty string if there is only a PDF."""
        return self.kept(f'source/{number.replace("/", "-")}.json',
                         lambda: document(self.get('/e-print/' + urllib.parse.quote(number))), '')


def unpack(body):
    """The TeX files by name. Nothing is written to disk, and what is too large when unpacked is left out."""
    try:
        with tarfile.open(fileobj=io.BytesIO(body), mode='r|*') as archive:
            files, room = {}, LARGEST
            for member in archive:
                room -= member.size
                if room < 0:
                    break
                if member.isfile() and member.name.lower().endswith(('.tex', '.ltx')):
                    files[member.name.removeprefix('./')] = archive.extractfile(member).read().decode(errors='replace')
            return files
    except (tarfile.TarError, OSError, EOFError):
        pass
    try:
        with gzip.open(io.BytesIO(body)) as single:
            text = single.read(LARGEST).decode(errors='replace')
    except (OSError, EOFError):
        return {}
    return {'main.tex': text} if '\\' in text and '\0' not in text and not text.startswith('%!') else {}


def document(body):
    files = {name: re.sub(r'(?<!\\)%.*', '', text) for name, text in unpack(body).items()}
    main = max(files, key=lambda name: ('\\documentclass' in files[name] or '\\documentstyle' in files[name],
                                        '\\begin{document}' in files[name], len(files[name])), default=None)
    if main is None:
        return ''

    def insert(text, depth):
        def part(match):
            name = match[1].strip().removeprefix('./')
            found = files.get(name) or files.get(name + '.tex')
            return insert(found, depth + 1) if found and depth < 5 else ''
        return re.sub(r'\\(?:input|include|subfile)\s*\{([^{}]*)\}', part, text)
    return insert(files[main], 0)[:LONGEST]


def squeeze(text):
    """What has to agree between a quote and its source: everything but space and labels."""
    return re.sub(r'\s+|\\label\s*\{[^{}]*\}', '', text)


def macros(text, source):
    """The definitions in the source of the commands that the text uses, and of those that they use."""
    lines = {}
    for line in source.splitlines():
        for match in MACRO.finditer(line):
            lines.setdefault(match[1] or match[2], line.strip())
    used, open_names = [], re.findall(r'\\[A-Za-z]+', text)
    while open_names:
        line = lines.pop(open_names.pop(), None)
        if line and len(line) < 500 and line not in used:
            used.append(line)
            open_names += re.findall(r'\\[A-Za-z]+', line)
    return sorted(used)
