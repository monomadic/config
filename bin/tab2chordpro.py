#!/usr/bin/env python3
"""
tab2chordpro: Convert guitar tab chord-over-lyric format to ChordPro v6.

Usage:
    tab2chordpro.py < input.txt > output.chordpro
    tab2chordpro.py --html < clipboard.html > output.chordpro
    tab2chordpro.py input.txt output.chordpro
"""

import argparse
import re
import sys
from html.parser import HTMLParser
from typing import List, Tuple


class UltimateGuitarHTML(HTMLParser):
    """Read the copied page without depending on generated CSS class names."""

    def __init__(self):
        super().__init__()
        self.heading = []
        self.artist = []
        self.header = []
        self.body = []
        self.widget = []
        self.labels = set()
        self.in_heading = self.in_artist = self.in_code = self.in_chart = False
        self.complete = False
        self.div_depth = 0

    def handle_starttag(self, tag, attrs):
        if self.complete:
            return
        if self.in_chart:
            # The rating widget's close button lives *inside* the pre.
            if tag == 'div':
                self.div_depth += 1
            elif tag == 'br' and not self.div_depth:
                self.body.append('\n')
            elif tag == 'span' and not self.div_depth:
                name = dict(attrs).get('data-name')
                if name:
                    self.labels.add(name)
        elif tag == 'h1':
            self.in_heading = True
        elif tag == 'a' and self.heading and not self.artist:
            self.in_artist = '/artist/' in (dict(attrs).get('href') or '')
        elif tag == 'code':
            self.in_code = True
        elif tag == 'pre' and self.in_code:
            self.in_chart = True

    def handle_endtag(self, tag):
        if tag == 'h1':
            self.in_heading = False
        elif tag == 'a':
            self.in_artist = False
        elif tag == 'code':
            self.in_code = False
        elif tag == 'div' and self.div_depth:
            self.div_depth -= 1
        elif tag == 'pre' and self.in_chart:
            self.in_chart = False
            self.complete = True

    def handle_data(self, data):
        if self.complete:
            return
        if self.in_chart:
            target = self.widget if self.div_depth else self.body
            target.append(data)
        elif self.in_heading:
            self.heading.append(data)
        elif self.in_artist:
            self.artist.append(data)
        elif self.artist:
            self.header.append(data)


class Tab2ChordPro:
    def __init__(self):
        self.lines = []
        self.header = []
        self.labels = set()
        self.metadata = {}
        self.output = []
        self._open = None  # currently open ChordPro environment, if any

    _KIND = r'\s+(?:Ukulele Chords|Chords|Bass Tab|Tab)(?:\s+\(ver \d+\))?'
    _HEADING = re.compile(r'^(.*?)' + _KIND + r'\s+by\s+(.+)$', re.I)
    _FOOTER = re.compile(
        r'^(?:Last update:.*|Please, rate this tab|Related tabs|More Versions|'
        r'Strumming pattern|Ultimate-Guitar\.com)$', re.I
    )
    _TAB = re.compile(r'^\s*(?:[A-Ga-g][#b]?)?\|[-\dXx|]+[-\d]')
    _SECTION = re.compile(r'^\[([^\[\]]+)\]$')
    _TRANSPOSE = re.compile(r'(?<!\S)Tr\.\s*([+−-]?\d{1,2})(?!\S)')

    def read_html(self, text: str) -> bool:
        """Return False for unrelated, incomplete or empty HTML so the caller can use text."""
        page = UltimateGuitarHTML()
        page.feed(text)
        page.close()
        title = ' '.join(''.join(page.heading).split())
        artist = ' '.join(''.join(page.artist).split())
        if not (page.complete and title and artist):
            return False
        # A layout that wraps actual music in divs needs the plain-text path.
        if ''.join(page.widget).strip() not in ('', 'X'):
            return False
        title = re.sub(self._KIND + '$', '', title, flags=re.I)
        self.metadata.update(title=title.removeprefix('Official '), artist=artist)
        self.header = [' '.join(page.header)]
        self.labels = page.labels
        self.lines = ''.join(page.body).expandtabs().splitlines()
        return any(self.is_chord_line(line) or self._TAB.match(line) for line in self.lines)

    def read_input(self, text: str) -> None:
        """Separate the Ultimate Guitar page from its preformatted chart."""
        lines = [line.expandtabs() for line in text.splitlines()]
        # Strip the rating widget only when there is evidence of a footer.
        # A standalone X in the music isn't a reliable boundary.
        for i, line in enumerate(lines):
            if self._FOOTER.fullmatch(line.strip()) or (
                    line.strip() == 'Rating' and i and lines[i - 1].strip() == 'X'):
                while i and not lines[i - 1].strip():
                    i -= 1
                if i and lines[i - 1].strip() == 'X':
                    i -= 1
                lines = lines[:i]
                break

        # Only scan for controls before the music. Keep the author's notes
        # between the last control and the first section.
        start = 0
        for i, line in enumerate(lines):
            s = line.strip()
            if self._SECTION.fullmatch(s) or self._TAB.match(s) or self.is_chord_line(s):
                break
            heading = self._HEADING.fullmatch(s)
            if heading:
                self.metadata.update(title=heading[1].removeprefix('Official '), artist=heading[2])
                start = i + 1
            elif not self.metadata and '[' not in s and (' by ' in s or (i and s.startswith('by '))):
                title, _, artist = s.partition(' by ')
                if s.startswith('by '):
                    title, artist = lines[i - 1].strip(), s[3:]
                title = re.sub(self._KIND + '$', '', title, flags=re.I)
                self.metadata.update(title=title.removeprefix('Official '), artist=artist.strip())
                start = i + 1
            elif (s == 'Transpose' or self._TRANSPOSE.fullmatch(s)
                  or re.search(r'\d views|^Author:|^(?:Tuning|Capo|Key|Tempo|Speed):', s)):
                start = i + 1
        self.header = lines[:start]
        self.lines = lines[start:]

    def extract_metadata(self) -> None:
        """Read metadata only from the header, never from lyrics or comments."""
        offset = 0
        for line in self.header:
            control = self._TRANSPOSE.search(line)
            if control:
                offset = int(control[1].replace('−', '-'))

            # Plain-text copies can join adjacent fields, e.g. "B EKey: FCapo: 2".
            line = re.sub(r'(?<=\S)(?=(?:Key|Capo|Tempo|Tuning):)', ' ', line)
            if 'Key:' in line:
                match = re.search(r'Key:\s*([A-G][#b]?m?)', line)
                if match:
                    self.metadata['key'] = match.group(1)

            capo = re.search(r'Capo:?\s*(\d+)', line, re.I)
            if capo:
                self.metadata['capo'] = capo[1]

            if 'Tempo:' in line:
                match = re.search(r'Tempo:\s*(\d+)', line)
                if match:
                    self.metadata['tempo'] = match.group(1)

            if 'Tuning:' in line:
                # "Tuning: E A D G B E" — a row of note names, possibly with
                # accidentals (Drop D: "D A D G B E", half-step down: "Eb Ab ...").
                match = re.search(r'Tuning:\s*((?:[A-G][#b]?(?:\s+|$)){4,8})', line)
                if match:
                    self.metadata['tuning'] = ' '.join(match.group(1).split())

        # UG already transposes the visible chords, but leaves Key at its
        # original pitch. Match chordpro-tui's spelling for transposed keys.
        if offset % 12 and 'key' in self.metadata:
            notes = ('C', 'C#', 'D', 'Eb', 'E', 'F', 'F#', 'G', 'G#', 'A', 'Bb', 'B')
            key = self.metadata['key']
            pitch = notes.index(key[0]) + key.count('#') - key.count('b')
            minor = 'm' if key.endswith('m') else ''
            self.metadata['key'] = notes[(pitch + offset) % 12] + minor

    # Keep numeric extensions (C4/7, E6/9, Eb7+) distinct from slash basses.
    _CHORD_TOKEN = re.compile(
        r'^[A-G][#b]?(?:min|mi|m|aug|\+|dim|0|h)?(?:maj|Maj|M|Δ)?(?:\d+(?:/\d+|\+)?)?'
        r'(?:sus\d?)?(?:add\d+)?(?:[b#]\d+)*(?:/[A-G][#b]?)?$'
    )
    _PROGRESSION = re.compile(r'(Intro|Solo|Interlude|Outro)\s*:\s*\((.+)\)', re.I)

    def chord_row(self, line: str):
        """Keep original columns, including spaces before voicing markers."""
        # A labeled progression stands alone. Only accept it when the entire
        # parenthesized part parses as chords, so playing notes stay intact.
        label = ''
        progression = self._PROGRESSION.fullmatch(line.strip())
        if progression:
            label, line = progression.groups()
        chords = []
        repeat = ''
        for m in re.finditer(r'\S+', line):
            token = m[0]
            if repeat:
                return None
            # Only some chords have data-name spans. Accept their spellings
            # alongside ordinary chord tokens, using the visible text's columns.
            name = token.rstrip('*')
            if self._CHORD_TOKEN.fullmatch(name) or name in self.labels:
                chords.append((token, m.start()))
            elif chords and token == '*':
                chord, col = chords[-1]
                chords[-1] = (chord + '*', col)
            elif chords and re.fullmatch(r'[xX]\d+', token):
                repeat = token
            else:
                return None
        return (chords, repeat, label) if chords else None

    def is_chord_line(self, line: str) -> bool:
        return self.chord_row(line) is not None

    def merge_chord_lyric(self, chords: List[Tuple[str, int]], lyric_line: str) -> str:
        """Merge chord line with lyric line by monospaced column position.

        Chord and lyric lines are assumed to share a monospaced coordinate
        system: a chord at column N belongs over whatever the lyric has at
        column N. Chords whose column falls within a word are anchored to the
        start of that word; chords landing on whitespace attach to the next
        word; chords past the end of the lyric are appended at the end.
        """
        # Absolute columns matter, so don't strip leading whitespace.
        result = lyric_line.rstrip()
        end = len(result)

        inserts = []   # (anchor_column, source_column, chord)
        trailing = []  # chords past the end of the lyric

        for chord, pos in chords:
            if pos >= end:
                trailing.append(chord)
            else:
                inserts.append((self._word_anchor(result, pos), pos, chord))

        # Insert right-to-left so earlier indices stay valid. When several
        # chords snap to the same anchor (e.g. a leading-whitespace pickup
        # chord and the chord over the first word), break the tie by source
        # column so the right-most chord is inserted first and left-to-right
        # order survives: [C][C/E]When, not [C/E][C]When.
        for anchor, _src, chord in sorted(inserts, key=lambda x: (x[0], x[1]), reverse=True):
            result = result[:anchor] + f'[{chord}]' + result[anchor:]

        if trailing:
            result = result.rstrip() + ' ' + ''.join(f'[{c}]' for c in trailing)

        return result.lstrip()

    def _word_anchor(self, text: str, pos: int) -> int:
        """Return the start column of the word at/after ``pos``."""
        n = len(text)
        if pos >= n:
            return n
        # Landed on whitespace: move forward to the next word.
        while pos < n and text[pos].isspace():
            pos += 1
        if pos >= n:
            return n
        # Landed inside a word: move back to its start.
        while pos > 0 and not text[pos - 1].isspace():
            pos -= 1
        return pos

    def process(self) -> None:
        """Process lines and build ChordPro output."""
        i = 0
        in_notes = True
        while i < len(self.lines):
            line = self.lines[i]
            stripped = line.strip()
            i += 1
            if not stripped:
                if self.output and self.output[-1]:
                    self.output.append('')
                continue

            section = self._SECTION.fullmatch(stripped)
            if section:
                in_notes = False
                self._open_section(section[1])
                continue

            if self._TAB.match(line):
                in_notes = False
                self._close_section()
                self.output.append('{start_of_tab}')
                self.output.append(line.rstrip())
                while i < len(self.lines) and self._TAB.match(self.lines[i]):
                    self.output.append(self.lines[i].rstrip())
                    i += 1
                self.output.append('{end_of_tab}')
                continue

            row = self.chord_row(line)
            if row:
                in_notes = False
                chords, repeat, label = row
                if label:
                    self._open_section(label)
                following = self.lines[i] if i < len(self.lines) else ''
                if (not label and not repeat and following.strip() and not self.is_chord_line(following)
                        and not self._SECTION.fullmatch(following.strip())
                        and not self._TAB.match(following)
                        and not following.strip().startswith(('***', '| '))):
                    self.output.append(self.merge_chord_lyric(chords, following))
                    i += 1
                else:
                    markers = [f'[{c}]' for c, _ in chords]
                    if repeat:
                        markers.append(f'[*{repeat}]')
                    self.output.append(' '.join(markers))
                continue

            if re.fullmatch(r'\*{4,}', stripped):
                continue
            if (in_notes and self.header) or stripped.startswith('| '):
                self.output.append(f'{{comment: {stripped}}}')
            else:
                self.output.append(stripped)

        # Close whatever section is still open at the end of the song.
        self._close_section()
        # Drop any trailing blank left behind.
        while self.output and self.output[-1] == '':
            self.output.pop()

    # ChordPro environments we wrap in start_of_/end_of_ tags. Everything
    # else (intro, outro, interlude, tab, solo, ...) is left sectionless —
    # the ChordPro docs recommend not fabricating environments for these.
    ENVIRONMENTS = {'verse', 'chorus', 'bridge'}

    def _parse_section_type(self, section: str) -> str:
        """Map a section label to a ChordPro environment name, or ''."""
        section_lower = section.lower()
        if 'verse' in section_lower:
            return 'verse'
        elif 'chorus' in section_lower:
            return 'chorus'
        elif 'bridge' in section_lower:
            return 'bridge'
        else:
            return ''

    def _open_section(self, section: str) -> None:
        """Close any open section and open the new one.

        Environment sections (verse/chorus/bridge) are wrapped without a
        label — "Verse 1" / "Verse 2" numbering from the source is dropped,
        a verse is just a verse. Anything else becomes a plain comment and
        stays sectionless.
        """
        self._close_section()
        section_type = self._parse_section_type(section)

        if section_type in self.ENVIRONMENTS:
            self.output.append(f'{{start_of_{section_type}}}')
            self._open = section_type
        else:
            self.output.append(f'{{comment: {section}}}')

    def _close_section(self) -> None:
        """Emit an end tag for the currently open environment, if any."""
        if not getattr(self, '_open', None):
            return
        # Don't let trailing blank lines land inside the environment.
        while self.output and self.output[-1] == '':
            self.output.pop()
        self.output.append(f'{{end_of_{self._open}}}')
        self.output.append('')
        self._open = None

    def add_metadata_header(self) -> None:
        """Prepend metadata to output."""
        header = []

        if 'title' in self.metadata:
            header.append(f'{{title: {self.metadata["title"]}}}')
        if 'artist' in self.metadata:
            header.append(f'{{artist: {self.metadata["artist"]}}}')
        if 'key' in self.metadata:
            header.append(f'{{key: {self.metadata["key"]}}}')
        if 'capo' in self.metadata:
            header.append(f'{{capo: {self.metadata["capo"]}}}')
        if 'tempo' in self.metadata:
            header.append(f'{{tempo: {self.metadata["tempo"]}}}')
        if 'tuning' in self.metadata:
            header.append(f'{{tuning: {self.metadata["tuning"]}}}')

        if header:
            header.append('')
            self.output = header + self.output

    def get_output(self) -> str:
        """Return formatted ChordPro output."""
        return '\n'.join(self.output).strip() + '\n'


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--html', action='store_true', help='expect a copied Ultimate Guitar page')
    parser.add_argument('input', nargs='?')
    parser.add_argument('output', nargs='?')
    args = parser.parse_args()
    if args.input:
        with open(args.input, 'r') as f:
            text = f.read()
    else:
        # Read from stdin
        text = sys.stdin.read()

    converter = Tab2ChordPro()
    if args.html:
        if not converter.read_html(text):
            sys.exit(1)
    else:
        converter.read_input(text)
    converter.extract_metadata()
    converter.process()
    converter.add_metadata_header()

    if args.output:
        with open(args.output, 'w') as f:
            f.write(converter.get_output())
        print(f'Written to {args.output}', file=sys.stderr)
    else:
        # Write to stdout
        print(converter.get_output(), end='')


if __name__ == '__main__':
    main()
