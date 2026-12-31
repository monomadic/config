"""Exercise the importer with fake clipboard readers and a disposable library."""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest


BIN = Path(__file__).resolve().parents[2] / 'bin'
HEADER = """<h1><span>Left &amp; Right</span> Chords </h1>
<span>by </span><a href="https://www.ultimate-guitar.com/artist/test">Test Band</a>
<span>Tuning: </span><span>E A D G B E</span>
<span>Capo: </span><span>2nd fret</span>
<span>Key: </span><span>G</span>"""
BODY = """Keep the star by the chord
[Intro]
e|----0---|
B|----1---|

[Verse 1]
F *     C5
One two three
Dm*
Walk by me
[Break]
G/B Dmaj7 X2
F
[Chorus]
C
Light
X
Am
End"""
HTML = (HEADER + '<code><pre>' + BODY.replace('F *', '<span data-name="F">F</span> *')
        .replace('Dm*\n', 'Dm*<br>') + '<div>X</div></pre></code><p>Rating</p>')
TEXT = """Tabs
Left & Right Chords by Test Band
100 views
Author: someone
Transpose
Tuning: E A D G B E
Capo: 2nd fret
Key: G
""" + BODY + "\nX\nLast update: yesterday\nRating\nRelated tabs\n"


class ImportTests(unittest.TestCase):
    def run_import(self, html='', text='', stdin=None, success=True):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            library = root / 'library'
            library.mkdir()
            for name, value in [('osascript', html), ('pbpaste', text)]:
                (root / (name + '.txt')).write_text(value)
                reader = root / name
                reader.write_text('#!/bin/sh\necho "${0##*/}" >> "$0.calls"\ncat "$0.txt"\n')
                reader.chmod(0o755)
            result = subprocess.run(
                [BIN / 'chordpro-from-clipboard', '--no-open', '--library', library]
                + (['--stdin'] if stdin is not None else []),
                env={**os.environ, 'PATH': f"{root}:{BIN}:{os.environ['PATH']}"},
                input=stdin or '', text=True, capture_output=True,
            )
            self.assertEqual(result.returncode == 0, success, result.stderr)
            self.assertEqual((root / 'osascript.calls').exists(), stdin is None)
            self.assertEqual((root / 'pbpaste.calls').exists(),
                             stdin is None and 'Ultimate Guitar HTML' not in result.stdout)
            files = list(library.iterdir())
            if not success:
                self.assertEqual(files, [])
                return
            self.assertEqual(len(files), 1)
            return files[0].read_text()

    def test_html_and_plain_page_match(self):
        chart = self.run_import(HTML, 'unrelated plain text')
        self.assertEqual(chart, self.run_import(text=TEXT.replace('\n', '\r\n')))
        self.assertEqual(chart, self.run_import(HTML, stdin=TEXT))
        self.assertIn('{title: Left & Right}\n{artist: Test Band}', chart)
        self.assertIn('{key: G}\n{capo: 2}\n{tuning: E A D G B E}', chart)
        self.assertIn('{comment: Keep the star by the chord}', chart)
        self.assertIn('{start_of_tab}\ne|----0---|\nB|----1---|\n{end_of_tab}', chart)
        self.assertIn('[F*]One two [C5]three\n[Dm*]Walk by me', chart)
        self.assertIn('[G/B] [Dmaj7] [*X2]\n[F]\n{start_of_chorus}', chart)
        self.assertIn('[C]Light\nX\n[Am]End', chart)
        self.assertEqual(chart.count('\nX\n'), 1)
        self.assertNotIn('Rating', chart)

    def test_chord_hints_supplement_plain_tokens(self):
        html = HEADER + '<code><pre><span data-name="D7(b9)">D7(b9)</span> G\nHello  world</pre></code>'
        self.assertIn('[D7(b9)]Hello  [G]world', self.run_import(html))

    def test_transposed_page_uses_displayed_key_and_keeps_all_strings(self):
        html = (HEADER.split('<span>Tuning:')[0] + '<div>Tr. -5</div>'
                '<span>Tuning: </span><span>E A D G B E</span>'
                '<span>Key: </span><span>F</span><span>Capo: </span><span>No capo</span>'
                '<code><pre><span data-name="F">C</span>   G\nOne two</pre></code>')
        text = ('Left & Right Chords by Test Band\nTr. -5\n'
                'Tuning: E A D G B EKey: FCapo: No capo\nC   G\nOne two')
        expected = ('{title: Left & Right}\n{artist: Test Band}\n'
                    '{key: C}\n{tuning: E A D G B E}\n\n[C]One [G]two\n')
        self.assertEqual(self.run_import(html), expected)
        self.assertEqual(self.run_import(text=text), expected)

    def test_transpose_offsets_and_joined_metadata(self):
        for control, key, expected in [('Tr. +3', 'Bbm', 'C#m'), ('Tr. −2', 'C#', 'B'),
                                       ('Transpose', 'Db', 'Db'), ('Tr. 0', 'Db', 'Db')]:
            with self.subTest(control=control):
                text = (f'Test Chords by Band\n{control}\n'
                        f'Tuning: D A D F# A DCapo: 2nd fretKey: {key}\nC\nGo')
                chart = self.run_import(text=text)
                self.assertIn(f'{{key: {expected}}}\n{{capo: 2}}\n{{tuning: D A D F# A D}}', chart)
                self.assertIn('[C]Go', chart)
        chart = self.run_import(text='Test Chords by Band\nTr. -5\nC\nGo')
        self.assertNotIn('{key:', chart)
        self.assertNotIn('Tr.', chart)

    def test_numeric_slashes_trailing_plus_and_inline_progressions(self):
        body = ('Intro: (D4/7  A7)\nD4/7\nFirst line\nD4/7     A7\nTwo more words\n'
                'Ab7+\nNext line\nF\nSolo: (Em7   A7)\nFinal line')
        # UG sometimes wraps only the first part of a chord in a span.
        spans = body.replace('D4/7', '<span data-name="D4">D4</span>/7')
        chart = self.run_import(HEADER + '<code><pre>' + spans + '</pre></code>')
        self.assertEqual(chart, self.run_import(text=TEXT.replace(BODY, body)))
        self.assertIn('{comment: Intro}\n[D4/7] [A7]\n[D4/7]First line', chart)
        self.assertIn('[D4/7]Two more [A7]words\n[Ab7+]Next line', chart)
        self.assertIn('[F]\n{comment: Solo}\n[Em7] [A7]\nFinal line', chart)

    def test_only_labeled_chords_count_as_progressions(self):
        html = HEADER + '<code><pre>Intro: (E6/9 G/B)</pre></code>'
        self.assertIn('[E6/9] [G/B]', self.run_import(html))
        self.assertIn('Solo: (play softly)', self.run_import(text='Solo: (play softly)\nF\nGo'))

    def test_unusable_html_falls_back(self):
        for html in ('<pre>unrelated</pre>', HEADER + '<code><pre>G\nLost',
                     HEADER + '<code><pre>G\n<div>Missing lyrics</div></pre></code>',
                     HEADER + '<code><pre><div>X</div></pre></code>'):
            with self.subTest(html=html[-30:]):
                self.assertIn('[Am]End', self.run_import(html, TEXT))

    def test_plain_chart_without_sections(self):
        self.assertIn('[C]Go\n[Dm]', self.run_import(text='C\nGo\nDm\n'))

    def test_split_heading_and_tabs_only(self):
        chart = self.run_import(text='Example Tab\nby Band\nCapo: No capo\ne|---0--|\nX\nRating\n')
        self.assertEqual(chart, '{title: Example}\n{artist: Band}\n\n'
                                '{start_of_tab}\ne|---0--|\n{end_of_tab}\n')

    def test_empty_clipboard_leaves_no_file(self):
        self.run_import(success=False)


if __name__ == '__main__':
    unittest.main()
