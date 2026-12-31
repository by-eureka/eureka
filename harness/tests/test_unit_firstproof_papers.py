"""Quote published results from arXiv, with a stub of the site and of the model. No network."""
import gzip
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import types
import unittest
from unittest import mock
import urllib.error
import urllib.parse

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('ask', ROOT / 'scripts/firstproof-ask.py')
ask = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ask)
arxiv = sys.modules['firstproof_papers']

MAIN = r'''\documentclass{article}
\newcommand{\SR}{\mathrm{SR}}
\newcommand{\Hilb}{\mathrm{Hilb}(\SR)} % the series
\newcommand{\unused}{x}
\begin{document}
\input{sections/main}
\end{document}'''
SECTION = r'''\begin{theorem}\label{t}
  The series $\Hilb$ is a polynomial. % true
\end{theorem}'''
ENTRY = '''<entry><id>http://arxiv.org/abs/{id}</id><published>{published}T00:00:00Z</published>
<updated>{updated}T00:00:00Z</updated><title>On
  series</title><summary>We compute it.</summary><author><name>A. Author</name></author></entry>'''


def has_fts5():
    try:
        sqlite3.connect(':memory:').execute('CREATE VIRTUAL TABLE t USING fts5(a)')
        return True
    except sqlite3.OperationalError:
        return False


def archive(files):
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode='w:gz') as tar:
        for name, text in files.items():
            info = tarfile.TarInfo(name)
            info.size = len(text.encode())
            tar.addfile(info, io.BytesIO(text.encode()))
    return buffer.getvalue()


class Papers(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.path, self.asked, self.site = Path(folder.name), [], {}
        for patch in (mock.patch.object(arxiv, 'PAUSE', 0), mock.patch('urllib.request.urlopen', self.open),
                      mock.patch.object(tempfile, 'tempdir', folder.name)):
            patch.start()
            self.addCleanup(patch.stop)

    def open(self, url, timeout):
        self.asked.append(urllib.parse.unquote_plus(url.removeprefix(arxiv.SITE)))
        for part, body in self.site.items():
            if part in self.asked[-1]:
                if isinstance(body, Exception):
                    raise body
                return io.BytesIO(body)
        raise urllib.error.HTTPError(url, 404, 'not found', {}, None)

    def feed(self, *entries):
        return ('<feed xmlns="http://www.w3.org/2005/Atom">' + ''.join(
            ENTRY.format(id=i, published=p, updated=u) for i, p, u in entries) + '</feed>').encode()

    def test_a_date_limits_the_search_and_the_version(self):
        self.site['/api/query'] = self.feed(('2301.00001v3', '2023-01-01', '2026-06-01'), ('math/0101001v2', '2001-01-01', '2002-01-01'))
        site = arxiv.Arxiv(self.path, '20260430')
        self.assertEqual([p['id'] for p in site.search('the series', 5)], ['2301.00001v1', 'math/0101001v2'])
        self.assertIn('(all:series) AND submittedDate:[199001010000 TO 202604302359]', self.asked[0])
        self.assertEqual(site.search('the series', 5)[0]['title'], 'On series')
        self.assertEqual(len(self.asked), 1)

    def test_papers_are_found_by_their_numbers(self):
        self.site['/api/query'] = self.feed(('2301.00001v3', '2023-01-01', '2026-06-01'), ('2605.00001v1', '2026-05-01', '2026-05-01'))
        site = arxiv.Arxiv(self.path, '20260430')
        text = 'See arXiv:2301.00001v2, arxiv.org/abs/2605.00001, math/0101001, doi 10.1007/12301.00001 and pages 2399.12345.'
        self.assertEqual([p['id'] for p in site.named(text)], ['2301.00001v1'])
        self.assertEqual([p['id'] for p in site.search('arXiv:2301.00001v2 math/0101001 2605.00001', 1)], ['2301.00001v1'])
        self.assertEqual(self.asked[0], '/api/query?id_list=2301.00001,2605.00001,math/0101001&max_results=3')
        self.assertEqual(site.named('Theorem 1.2 of 2023.'), [])
        self.assertEqual(len(self.asked), 2)

    @unittest.skipUnless(has_fts5(), 'this SQLite has no FTS5')
    def test_the_index_ranks_by_rare_words_and_knows_each_version(self):
        def paper(number, title, created, categories='math.CO', authors='A. Miller'):
            return json.dumps({'id': number, 'title': title, 'authors': authors, 'abstract': 'On\n  graphs.', 'categories': categories,
                               'versions': [{'version': f'v{k}', 'created': date} for k, date in enumerate(created, 1)]}) + '\n'
        first, later = 'Mon, 2 Jan 2023 19:18:42 GMT', 'Fri, 1 May 2026 00:00:00 GMT'
        dump = ''.join([paper('2301.00001', 'Zeta functions\n of a graph', [first, later]), paper('2605.00001', 'Zeta functions', [later]),
                        paper('math/0101001', 'Colourings of graphs', [first], authors='B. C'),
                        paper('2301.00002', 'Zeta functions of galaxies', [first], 'astro-ph.GA')]).encode()
        index = self.path / 'arxiv.db'
        command = [sys.executable, '-I', str(ROOT / 'scripts/arxiv-index.py'), '--output', str(index), '--sha256']
        self.assertIn('checksum', subprocess.run([*command, 'x'], input=dump, capture_output=True).stderr.decode())
        self.assertNotEqual(subprocess.run(command[:-1], input=b'', capture_output=True).returncode, 0)
        self.assertNotEqual(subprocess.run(command[:-1], input=dump[:-9], capture_output=True).returncode, 0)
        self.assertFalse(index.exists())
        subprocess.run(command[:-1], input=dump, check=True, capture_output=True)
        index.unlink()
        subprocess.run([*command, hashlib.sha256(dump).hexdigest()], input=dump, check=True, capture_output=True)
        search = arxiv.Arxiv(self.path, '20260430', index=index).search
        self.assertEqual([p['id'] for p in search('the "Zeta functions" of graphs, Miller (2023)', 5)], ['2301.00001v1', 'math/0101001v1'])
        self.assertEqual(search('colouring', 5), [{'id': 'math/0101001v1', 'date': '2023-01-02', 'title': 'Colourings of graphs',
                                                     'abstract': 'On graphs.', 'authors': 'B. C'}])
        self.assertEqual({p['id'] for p in arxiv.Arxiv(self.path, index=index).search('zeta', 5)}, {'2301.00001v2', '2605.00001v1'})
        self.assertEqual((search('of the', 5), search('") OR title: *', 5)), ([], []))
        self.assertEqual([p['id'] for p in search('math/0101001 2301.00001', 1)], ['2301.00001v1', 'math/0101001v1'])
        self.assertEqual(self.asked, [])

    def test_the_source_is_one_text_without_comments(self):
        site = arxiv.Arxiv(self.path)
        self.site['/e-print/1'] = archive({'sections/main.tex': SECTION, './paper.tex': MAIN, '../../evil.tex': 'x', 'a.png': 'y'})
        self.site['/e-print/2'] = gzip.compress(MAIN.encode())
        self.site['/e-print/3'] = b'%PDF-1.5'
        self.site['/e-print/5'] = gzip.compress(b'%PLAIN TEX\n\\magnification 1200 Text.')
        self.site['/e-print/6'] = gzip.compress(b'%!PS-Adobe \\ 1')
        text = site.source('1')
        self.assertIn(r'The series $\Hilb$ is a polynomial.', text)
        self.assertNotIn('true', text)
        self.assertIn(r'\begin{document}', site.source('2'))
        self.assertIn('Text.', site.source('5'))
        self.assertEqual([site.source(number) for number in '346'], ['', '', ''])
        self.assertEqual(sorted(p.name for p in self.path.rglob('*.*') if p.suffix != '.lock'), [f'{n}.json' for n in '123456'])
        with mock.patch.object(arxiv, 'LARGEST', 200):
            self.assertEqual(arxiv.unpack(archive({'a.tex': 'x' * 150, 'b.tex': 'y' * 150})), {'a.tex': 'x' * 150})

    def test_a_busy_site_gets_longer_pauses_and_no_failure_is_kept(self):
        self.site[''] = urllib.error.HTTPError('', 429, 'busy', {}, None)
        pauses = []
        with mock.patch.object(arxiv, 'PAUSE', 3), mock.patch('time.sleep', pauses.append), mock.patch('time.time', lambda: 1e9):
            site = arxiv.Arxiv(self.path)
            site.shared.touch()
            os.utime(site.shared, (0, 0))
            self.assertEqual(site.search('x', 5), [])
            self.assertEqual(pauses, [0, 6, 12, 24, 48, 60])
            self.site = {'/api/query': self.feed(('2301.00001v1', '2023-01-01', '2023-01-01'))}
            self.assertEqual(len(site.search('x', 5)), 1)
            site.search('y', 5)
            # Another process keeps to the same pauses.
            arxiv.Arxiv(self.path / 'other').search('y', 5)
            self.assertEqual(pauses[6:], [60, 3, 3])
        self.assertEqual(len(list(self.path.rglob('*.json'))), 3)

    def test_nothing_is_asked_after_the_deadline(self):
        self.assertEqual(arxiv.Arxiv(self.path, seconds=0).source('1'), '')
        self.assertEqual(self.asked, [])

    def test_only_passages_that_are_in_the_paper_reach_the_author(self):
        self.site['/api/query'] = self.feed(('2301.00001v1', '2023-01-01', '2023-01-01'), ('2301.00002v1', '2023-01-01', '2023-01-01'))
        self.site['/e-print/2301.00001v1'] = archive({'paper.tex': MAIN, 'sections/main.tex': SECTION})
        questions = self.path / 'questions'
        questions.mkdir()
        (questions / 'a.tex').write_text('Is it a polynomial?')
        prompts = []

        def request(_, prompt, effort, tokens, step):
            prompts.append(prompt)
            if '<paper>' in prompt:
                return ('<quote name="Theorem 1">\n\\begin{theorem}\nThe series  $\\Hilb$ is a polynomial.\n\\end{theorem}\n</quote>\n'
                        '<quote name="Theorem 2">\nThe series $\\Hilb$ is a monomial.\n</quote>')
            return '2301.00001\narXiv:2301.00002v1\n9999.99999' if '<papers>' in prompt else 'a series\n\npolynomial Hilbert'
        args = types.SimpleNamespace(questions=questions, out=self.path / 'out', notes=None, papers=None, effort='max',
                                     referee_effort='low', max_output_tokens=9, arxiv=arxiv.Arxiv(self.path / 'out/arxiv'),
                                     base_url='http://127.0.0.1:1/v1', retry_seconds=0)
        with mock.patch.object(ask.Model, 'request', request):
            ask.papers(args, ask.Model(args), 'a.tex', 0)
        notes = (self.path / 'out/a.md').read_text()
        self.assertIn('## arXiv:2301.00001v1, A. Author, On series (2023)', notes)
        self.assertIn('is a polynomial', notes)
        self.assertNotIn('monomial', notes)
        self.assertIn('\\newcommand{\\Hilb}{\\mathrm{Hilb}(\\SR)}\n\\newcommand{\\SR}{\\mathrm{SR}}', notes)
        self.assertNotIn('unused', notes)
        self.assertEqual(len(prompts), 4)  # The second round finds nothing new, so nobody has to pick.
        self.assertIn('arXiv:2301.00001v1', prompts[-1])
        # A paper that the question names is read before any search.
        (questions / 'b.tex').write_text('Is the series of arXiv:2301.00001 a polynomial?')
        prompts.clear()
        with mock.patch.object(ask.Model, 'request', request):
            ask.papers(args, ask.Model(args), 'b.tex', 0)
        self.assertIn('<paper>', prompts[0])
        self.assertIn('arXiv:2301.00001v1', prompts[1])
        self.assertIn('is a polynomial', (self.path / 'out/b.md').read_text())
        args.papers = args.out
        self.assertIn('Published results, copied word for word', ask.with_notes(args, 'a.tex', 'Is it a polynomial?'))

    def test_a_citation_that_its_paper_contradicts_turns_the_article_down(self):
        self.site['/api/query'] = self.feed(('2301.00001v1', '2023-01-01', '2023-01-01'))
        self.site['/e-print/2301.00001v1'] = archive({'paper.tex': MAIN, 'sections/main.tex': SECTION})
        cited = '<result name="Theorem of A">\n<statement>The series is a monomial.</statement>\n<search>series polynomial</search>\n</result>'
        quote = '<quote name="Theorem 1">\nThe series $\\Hilb$ is a polynomial.\n</quote>'
        for verdicts, cites, quotes, expected in ((['wrong', 'right', 'wrong'], cited, quote, True), (['wrong', 'right', 'unclear'], cited, quote, False),
                                                  ([], cited, 'NONE', False), ([], 'NONE', quote, False)):
            left = list(verdicts)

            def request(_, prompt, effort, tokens, step):
                if '<passages>' in prompt:
                    self.assertIn('is a polynomial', prompt)
                    self.assertIn('is a monomial', prompt)
                    return f'CITATION: {left.pop()}\nIt says polynomial.'
                return quotes if '<paper>' in prompt else '2301.00001' if '<papers>' in prompt else cites
            work = Path(tempfile.mkdtemp())
            args = types.SimpleNamespace(out=work, effort='max', referee_effort='low', max_output_tokens=9, arxiv=arxiv.Arxiv(work / 'arxiv'),
                                         base_url='http://127.0.0.1:1/v1', retry_seconds=0)
            with mock.patch.object(ask.Model, 'request', request):
                report = ask.misquoted(args, ask.Model(args), work, {'question': 'Is it a polynomial?', 'article': 'By A it is a monomial.'})
            self.assertEqual(('misquotes' in report, 'It says polynomial.' in report), (expected, expected))
            self.assertEqual(left, [])

    def test_a_result_that_its_paper_does_not_prove_in_this_case_turns_the_article_down(self):
        """Only the readers of the whole paper can tell. They read the papers that the article names and that were quoted."""
        self.site['/e-print/2301.00001v1'] = archive({'paper.tex': MAIN, 'sections/main.tex': SECTION})
        quotes = '## arXiv:2301.00001v1, A. Author, On series (2023)\n\n## arXiv:2301.00002v1, A. Author, More on series (2023)'
        for article, verdicts, expected in (('By arXiv:2301.00001 it is.', ['beyond', 'covered', 'beyond'], True),
                                            ('By arXiv:2301.00001 it is.', ['beyond', 'unclear', 'covered'], True),
                                            ('By arXiv:2301.00001 it is.', ['covered', 'unclear', 'covered'], False),
                                            ('By arXiv:2301.00002 it is.', [], False), ('It is.', [], False)):
            left = list(verdicts)

            def request(_, prompt, effort, tokens, step):
                self.assertIn('The series $\\Hilb$ is a polynomial.', prompt)
                self.assertNotIn('More on series', prompt)
                return f'USE: {left.pop()}\nThe proof needs a finite sum.'
            work = Path(tempfile.mkdtemp())
            args = types.SimpleNamespace(out=work, effort='max', referee_effort='low', max_output_tokens=9, arxiv=arxiv.Arxiv(work / 'arxiv'),
                                         base_url='http://127.0.0.1:1/v1', retry_seconds=0)
            with mock.patch.object(ask.Model, 'request', request):
                report = ask.unproved(args, ask.Model(args), work, {'question': f'Is it?\n\n{quotes}', 'article': article}, 'Is it?')
            self.assertEqual('needs a finite sum' in report, expected)
            self.assertEqual(left, [])

    def test_nothing_is_accepted_before_the_search_for_papers_ends(self):
        """The papers arrive after the quick votes. The readers at full effort see them, and one that never ends holds
        nobody up for ever."""
        for ends in (True, False):
            work = Path(tempfile.mkdtemp())
            (work / 'questions').mkdir()
            (work / 'questions/a.tex').write_text('Is it a polynomial?')
            args = types.SimpleNamespace(out=work / 'out', questions=work / 'questions', notes=None, papers=work / 'papers', effort='max',
                                         referee_effort='low', max_output_tokens=9, votes=2, revisions=0, retry_seconds=0.01,
                                         base_url='http://127.0.0.1:1/v1', papers_end=time.monotonic() + (60 if ends else 0.2),
                                         second=None)
            prompts, waited = [], []

            def pause(seconds):
                waited.append(seconds)
                if ends and len(waited) == 3:
                    ask.save(args.papers / 'a.md', 'The definition asks for more.')
                    ask.save(args.papers / 'searched/a', '')
                time.monotonic() < args.papers_end and threading.Event().wait(0.01)

            def request(_, prompt, effort, tokens, step):
                prompts.append((Path(step).name, 'asks for more' in prompt))
                return 'ERROR: none' if 'critic' in step else 'NONE' if 'cited' in step else 'VERDICT: accept'
            with (mock.patch.object(ask.Model, 'request', request), mock.patch.object(ask.time, 'sleep', pause),
                  mock.patch.object(ask, 'compiled', lambda *_: ('An article.', '')), mock.patch.object(ask, 'BETTER', 0)):
                ask.answer(args, ask.Model(args), 'a.tex', 0)
            self.assertTrue((args.out / 'accepted/a.tex').exists())
            seen = {name.partition('-')[0]: papers for name, papers in prompts if name != 'reply'}
            self.assertEqual(seen, {'vote': False, 'cited': False, 'strict': ends, 'asked': ends, 'known': ends, 'critic': False, 'split': ends, 'step': ends})
            self.assertGreaterEqual(len(waited), 3)

    def test_the_readers_see_papers_that_came_while_the_author_wrote(self):
        work = Path(tempfile.mkdtemp())
        (work / 'questions').mkdir()
        (work / 'questions/a.tex').write_text('Is it a polynomial?')
        args = types.SimpleNamespace(out=work / 'out', questions=work / 'questions', notes=None, papers=work / 'papers', effort='max',
                                     referee_effort='low', max_output_tokens=9, votes=2, revisions=0, retry_seconds=0,
                                     base_url='http://127.0.0.1:1/v1', papers_end=0)
        prompts = []

        def request(_, prompt, effort, tokens, step):
            prompts.append('asks for more' in prompt)
            ask.save(args.papers / 'a.md', 'The definition asks for more.')
            return 'VERDICT: reject'
        with mock.patch.object(ask.Model, 'request', request), mock.patch.object(ask, 'compiled', lambda *_: ('An article.', '')):
            ask.answer(args, ask.Model(args), 'a.tex', 0)
        self.assertEqual(prompts, [False, True])

    def test_only_a_finished_reply_is_kept(self):
        """A stream that breaks or stays empty is asked for again. One that ran out of tokens is not."""
        def stream(content, finish):
            event = {'choices': [{'delta': {'content': content}, 'finish_reason': finish}]}
            return io.BytesIO(f': OPENROUTER PROCESSING\n\ndata: {json.dumps(event)}\n\n'.encode())
        key = self.path / 'key'
        key.write_text('k')
        args = types.SimpleNamespace(out=self.path, api_key_file=key, base_url='http://127.0.0.1:1/v1', model='m', retry_seconds=0)
        for number, (streams, expected) in enumerate([([('half', None), ('VERDICT', 'error'), ('', 'stop'), ('fine', 'stop')], 'fine'),
                                                      ([('half', 'length')], ''), ([(' ', 'stop')] * 3, '')]):
            model, left = ask.Model(args), list(streams)
            model.open = lambda *_, **__: stream(*left.pop(0))
            self.assertEqual(model.reply(self.path / f'{number}.md', 'p', 'low', 9), expected)
            self.assertEqual(left, [])


if __name__ == '__main__':
    unittest.main()
