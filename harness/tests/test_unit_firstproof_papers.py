"""Quote published results from arXiv, with a stub of the site and of the model. No network."""
import gzip
import importlib.util
import io
from pathlib import Path
import sys
import tarfile
import tempfile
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
        for patch in (mock.patch.object(arxiv, 'PAUSE', 0), mock.patch('urllib.request.urlopen', self.open)):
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
        self.assertEqual([p['id'] for p in site.search('ti:series', 5)], ['2301.00001v1', 'math/0101001v2'])
        self.assertIn('(ti:series) AND submittedDate:[199001010000 TO 202604302359]', self.asked[0])
        self.assertEqual(site.search('ti:series', 5)[0]['title'], 'On series')
        self.assertEqual(len(self.asked), 1)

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
        self.assertEqual(sorted(p.name for p in self.path.rglob('*') if p.is_file()), [f'{n}.json' for n in '123456'])
        with mock.patch.object(arxiv, 'LARGEST', 200):
            self.assertEqual(arxiv.unpack(archive({'a.tex': 'x' * 150, 'b.tex': 'y' * 150})), {'a.tex': 'x' * 150})

    def test_a_busy_site_gets_longer_pauses_and_no_failure_is_kept(self):
        self.site[''] = urllib.error.HTTPError('', 429, 'busy', {}, None)
        pauses = []
        with mock.patch.object(arxiv, 'PAUSE', 3), mock.patch('time.sleep', pauses.append), mock.patch('time.monotonic', lambda: 0.0):
            site = arxiv.Arxiv(self.path)
            self.assertEqual(site.search('all:x', 5), [])
            self.assertEqual(pauses, [0, 6, 12, 24, 48, 60])
            self.site = {'/api/query': self.feed(('2301.00001v1', '2023-01-01', '2023-01-01'))}
            self.assertEqual(len(site.search('all:x', 5)), 1)
            site.search('all:y', 5)
            self.assertEqual(pauses[6:], [60, 3])
        self.assertEqual(len(list(self.path.rglob('*.json'))), 2)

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
            return '2301.00001\narXiv:2301.00002v1\n9999.99999' if '<papers>' in prompt else '- ti:series\n\nall:polynomial'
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
        args.papers = args.out
        self.assertIn('Published results, copied word for word', ask.with_notes(args, 'a.tex', 'Is it a polynomial?'))


if __name__ == '__main__':
    unittest.main()
