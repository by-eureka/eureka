"""Search arXiv and read papers from recorded API responses, without the network."""
from contextlib import redirect_stderr, redirect_stdout
import importlib.util
from io import BytesIO, StringIO
import os
from pathlib import Path
import re
import runpy
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch
import urllib.error
import urllib.parse

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / 'scripts/literature.py'
FIXTURES = Path(__file__).resolve().parent / 'fixtures'
RECORDED = FIXTURES / 'literature'
spec = importlib.util.spec_from_file_location('literature', SCRIPT)
lit = importlib.util.module_from_spec(spec)
spec.loader.exec_module(lit)

# Edge cases the recorded responses lack: many authors, a journal reference, an
# empty DOI, a primary category listed last or not at all, and a missing title.
AUTHOR = '<author><name>Author {}</name></author>'
SYNTHETIC = f'''<?xml version='1.0' encoding='UTF-8'?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:arxiv="http://arxiv.org/schemas/atom">
  <entry>
    <id>http://arxiv.org/abs/2601.00001v1</id>
    <title>Many
      authors</title>
    <published>2026-01-05T00:00:00Z</published>
    <summary>Seven authors.</summary>
    <category term="math.NT"/>
    <category term="math.CO"/>
    <arxiv:primary_category term="math.CO"/>
    <arxiv:journal_ref>J. Fixtures 1 (2026)</arxiv:journal_ref>
    <arxiv:doi></arxiv:doi>
    {''.join(AUTHOR.format(number) for number in range(1, 8))}
  </entry>
  <entry>
    <id>http://arxiv.org/abs/2601.00002v3</id>
    <title/>
    <published>2026-01-06T00:00:00Z</published>
    <category term="math.LO"/>
    <arxiv:primary_category term="cs.LO"/>
  </entry>
  <entry>
    <id>http://arxiv.org/abs/2601.00003v1</id>
    <category term="math.GT"/>
  </entry>
</feed>'''.encode()


class Arxiv:
    """Answers requests in order and records their URLs."""

    def __init__(self, *answers):
        self.answers, self.urls = list(answers), []

    def __call__(self, request, timeout):
        self.urls.append(request.full_url)
        assert request.get_header('User-agent') == lit.AGENT and timeout == lit.TIMEOUT
        answer = self.answers.pop(0)
        if isinstance(answer, Exception):
            raise answer
        return BytesIO(answer)

    def query(self, number):
        return dict(urllib.parse.parse_qsl(urllib.parse.urlsplit(self.urls[number]).query))


def recorded(name):
    return (RECORDED / f'{name}.xml').read_bytes()


def busy(code):
    return urllib.error.HTTPError(lit.API, code, 'busy', {}, None)


class Literature(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.home = Path(temp.name)
        self.sleeps = []
        for target in [patch.object(lit.time, 'sleep', self.sleeps.append),
                       patch.object(lit, 'PDFTOTEXT', str(FIXTURES / 'pdftotext.py')),
                       patch.dict(os.environ, {'HOME': str(self.home)})]:
            target.start()
            self.addCleanup(target.stop)

    def run_cli(self, arxiv, *argv):
        with patch.object(lit.urllib.request, 'urlopen', arxiv), \
             redirect_stdout(StringIO()) as output, redirect_stderr(StringIO()) as errors:
            code = lit.main(list(argv))
        self.errors = errors.getvalue()
        return code, output.getvalue()

    def test_search_lists_the_best_matches_with_what_a_citation_needs(self):
        arxiv = Arxiv(recorded('search'))
        code, printed = self.run_cli(arxiv, 'search', 'Erdos', 'Szekeres', 'convex', '--max', '2')
        self.assertEqual(code, 0)
        self.assertEqual(arxiv.query(0), {'search_query': 'all:Erdos AND all:Szekeres AND all:convex',
                                          'start': '0', 'max_results': '2', 'sortBy': 'relevance'})
        self.assertTrue(printed.startswith('1. arXiv:1604.08657v2 (2016, math.CO cs.CG)\n'
                                           '   On the Erdos-Szekeres convex polygon problem\n'
                                           '   Andrew Suk\n   Let $ES(n)$ be the smallest integer'), printed)
        self.assertIn('2. arXiv:math/0611802v1 (2006, math.CO math.MG)\n', printed)
        self.assertIn('\n   Iosif Pinelis\n   The Erdos-Szekeres theorem states', printed)

        # A query in arXiv's own syntax is sent as written.
        arxiv = Arxiv(recorded('empty'))
        code, printed = self.run_cli(arxiv, 'search', 'au:Suk AND ti:convex')
        self.assertEqual(arxiv.query(0)['search_query'], 'au:Suk AND ti:convex')
        self.assertEqual(printed, "No arXiv results for 'au:Suk AND ti:convex'. Try fewer or broader words.\n")

        code, printed = self.run_cli(Arxiv(SYNTHETIC), 'search', 'fixtures')
        self.assertIn('1. arXiv:2601.00001v1 (2026, math.CO math.NT)\n   Many authors\n'
                      '   Author 1, Author 2, Author 3, Author 4, Author 5, Author 6, et al.\n   Seven authors.\n',
                      printed)
        self.assertIn('2. arXiv:2601.00002v3 (2026, math.LO)\n   \n', printed)
        self.assertIn('3. arXiv:2601.00003v1 (, math.GT)\n', printed)

    def test_fetch_prints_the_citation_abstract_and_text_a_page_at_a_time(self):
        pdf = '%PDF-1.4 fixture\n' + 'Theorem 1. ' * 10
        arxiv = Arxiv(recorded('paper'), pdf.encode())
        code, printed = self.run_cli(arxiv, 'fetch', 'arXiv:1604.08657', '--chars', '30')
        self.assertEqual(code, 0, self.errors)
        self.assertEqual(arxiv.query(0), {'id_list': '1604.08657', 'max_results': '1'})
        self.assertEqual(arxiv.urls[1], 'https://arxiv.org/pdf/1604.08657v2')
        self.assertTrue(printed.startswith(
            'Cite as: Andrew Suk. On the Erdos-Szekeres convex polygon problem. arXiv:1604.08657v2, 2016.\n'
            'Categories: math.CO, cs.CG\n\nAbstract: Let $ES(n)$'), printed)
        self.assertIn('Text, characters 0-30 of 110:\n\nTheorem 1. Theorem 1. Theorem \n'
                      '\n[Read on with: literature fetch 1604.08657v2 --start 30]\n', printed)
        cache = self.home / '.cache/literature'
        self.assertEqual(sorted(path.name for path in cache.iterdir()), ['1604.08657v2.txt'])

        # Reading on uses the saved text, and the last page has no pointer.
        for link in ['https://arxiv.org/abs/1604.08657v2', 'https://arxiv.org/pdf/1604.08657v2.pdf']:
            arxiv = Arxiv(recorded('paper'))
            code, printed = self.run_cli(arxiv, 'fetch', link, '--start', '99')
            self.assertEqual(arxiv.query(0)['id_list'], '1604.08657v2')
            self.assertTrue(printed.endswith('Text, characters 99-110 of 110:\n\nTheorem 1. \n'), printed)

        # Old-style ids keep their archive: the second recorded search result alone.
        old = re.sub(rb'<entry>.*?</entry>', b'', recorded('search'), count=1, flags=re.S)
        arxiv = Arxiv(old, b'%PDF\nAn old paper.')
        code, printed = self.run_cli(arxiv, 'fetch', 'math/0611802')
        self.assertEqual((code, arxiv.query(0)['id_list']), (0, 'math/0611802'))
        self.assertEqual(arxiv.urls[1], 'https://arxiv.org/pdf/math/0611802v1')
        self.assertTrue(printed.startswith('Cite as: Iosif Pinelis. An order-refined'), printed)
        self.assertTrue((cache / 'math_0611802v1.txt').is_file())

        # Journal references are printed.
        code, printed = self.run_cli(Arxiv(SYNTHETIC, b'%PDF\nText.'), 'fetch', '2601.00001')
        self.assertIn('Categories: math.CO, math.NT\nJournal: J. Fixtures 1 (2026)\n\nAbstract: Seven', printed)
        self.assertNotIn('DOI', printed)
        self.assertTrue(printed.endswith('Text, characters 0-5 of 5:\n\nText.\n'), printed)

    def test_fetch_reports_missing_papers_tools_and_unreadable_pdfs(self):
        code, _ = self.run_cli(Arxiv(recorded('missing')), 'fetch', '2612.99999')
        self.assertEqual((code, self.errors), (1, 'literature: arXiv has no paper 2612.99999\n'))

        with patch.object(lit, 'PDFTOTEXT', 'no-such-pdftotext'):
            code, printed = self.run_cli(Arxiv(recorded('paper')), 'fetch', '1604.08657')
        self.assertEqual(code, 0)
        self.assertTrue(printed.endswith('The full text needs pdftotext (from poppler-utils), '
                                         'which is not installed here.\n'), printed)

        cache = self.home / '.cache/literature'
        code, _ = self.run_cli(Arxiv(recorded('paper'), b'%PDF\n% broken'), 'fetch', '1604.08657')
        self.assertEqual(code, 1)
        self.assertTrue(self.errors.startswith('literature: pdftotext could not read the PDF: Syntax Error'))
        self.assertEqual(list(cache.iterdir()), [])
        with patch.object(lit, 'CONVERT_TIMEOUT', 0.5):
            code, _ = self.run_cli(Arxiv(recorded('paper'), b'%PDF\n% slow'), 'fetch', '1604.08657')
        self.assertEqual((code, self.errors), (1, 'literature: pdftotext took longer than 0.5 seconds\n'))
        self.assertEqual(list(cache.iterdir()), [])

        for bad in ['1604.086', 'see 1604.08657', '../etc/passwd']:
            with self.subTest(bad=bad), redirect_stderr(StringIO()) as errors, self.assertRaises(SystemExit) as stop:
                lit.main(['fetch', bad])
            self.assertEqual(stop.exception.code, 2)
            self.assertIn('not an arXiv id', errors.getvalue())

    def test_busy_or_unreachable_arxiv_is_retried_and_then_reported(self):
        arxiv = Arxiv(busy(503), busy(429), recorded('empty'))
        code, printed = self.run_cli(arxiv, 'search', 'x')
        self.assertEqual((code, self.sleeps, len(arxiv.urls)), (0, [3, 6], 3))
        self.assertTrue(printed.startswith('No arXiv results'))

        self.sleeps.clear()
        code, _ = self.run_cli(Arxiv(busy(400)), 'search', 'x')
        self.assertEqual((code, self.sleeps), (1, []))
        self.assertTrue(self.errors.startswith('literature: arXiv answered 400 for https://export.arxiv.org/'))

        down = urllib.error.URLError('no route')
        code, _ = self.run_cli(Arxiv(down, TimeoutError('slow'), down), 'search', 'x')
        self.assertEqual((code, self.errors, self.sleeps), (1, 'literature: cannot reach arXiv: '
                                                                '<urlopen error no route>\n', [3, 6]))

        code, _ = self.run_cli(Arxiv(b'<html>maintenance</feed>'), 'search', 'x')
        self.assertEqual(code, 1)
        self.assertTrue(self.errors.startswith('literature: arXiv sent an unreadable response: mismatched tag'))

    def test_the_script_runs_as_a_command(self):
        with patch.object(sys, 'argv', ['literature', '--help']), redirect_stdout(StringIO()) as output, \
             self.assertRaises(SystemExit) as stop:
            runpy.run_path(str(SCRIPT), run_name='__main__')
        self.assertEqual(stop.exception.code, 0)
        self.assertIn('Find and read papers on arXiv', output.getvalue())


if __name__ == '__main__':
    unittest.main()
