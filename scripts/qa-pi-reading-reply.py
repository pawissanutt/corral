#!/usr/bin/env python3
"""T-2242: one representative ordinary reply in the installed launcher command (src/cli.ts chat) in an owned PTY.

For each Markdown style (Colorful, Quiet) on Corral Dark and Catppuccin Latte, a private fixture install answers
one prompt with a reply whose first part is prose-only Markdown (heading, paragraph with strong, emphasis, inline
code and a link, quote, bullets, a numbered step) followed by a `ts`-tagged fence. The reply is held twice: after
its first delta, which ends inside unfinished inline code (the partial frame), and after the completed prose,
before the fence arrives (the prose frame); then it settles. Each captured cell
keeps its SGR state, so the report names the ink and attributes of every Markdown element. A drag
across a body paragraph copies it (the visible words only: no SGR, no added label). Then the same chat
is opened again and its replayed reply must draw cell for cell like the settled live reply.

Offline fixture transport and fake control plane; private HOME/XDG; no display, so the copy reaches
only this PTY as OSC 52 (WT_SESSION routes Pi's WSL path there too).
Usage: python3 scripts/qa-pi-reading-reply.py <output-dir>
"""
import argparse
import base64
import codecs
import ctypes
import fcntl
import json
import os
from pathlib import Path
import pty
import re
import selectors
import shutil
import signal
import struct
import subprocess
import tempfile
import termios
import time
import unicodedata

parser = argparse.ArgumentParser()
parser.add_argument('output', type=Path)
args = parser.parse_args()
args.output.mkdir(parents=True, exist_ok=True)
repo = Path(__file__).resolve().parents[1]
package = repo / 'packages/corral-pi'
INCOMPLETE = re.compile(r'\x1b(?:\[[0-?]*[ -/]*|[\]_P^](?:[^\x07\x1b]|\x1b(?!\\))*\x1b?|[()])?\Z', re.S)
TOKEN = re.compile(r'\x1b\[([<=>?]?)([\d;:]*)[ -/]*([@-~])|\x1b[\]_P^].*?(?:\x07|\x1b\\)|\x1b[()].|\x1b.|[\x00-\x1f\x7f]|[^\x00-\x1f\x7f\x1b]+', re.S)

PROSE = ('## Reading check\n\n'
         'Body paragraph with **strong words**, *emphasis words*, `inline code` and a [docs link](https://example.test/docs).\n\n'
         '> Quoted guidance stays apart.\n\n'
         '- First bullet\n- Second bullet\n\n'
         '1. Numbered step\n\n'
         'Plain closing paragraph.\n\n')
FENCE = '```ts\nconst answer = "corral";\n```\n\nAFTER_FENCE'
SPLIT = PROSE.index('code`')  # The first delta ends inside unfinished inline code.
# Held after the first delta (unfinished inline code) and after the second (all the prose, no fence yet).
CHUNKS = [PROSE[:SPLIT], PROSE[SPLIT:], FENCE]
PLAIN = (0, 0, 0, 0, 0)  # fg, bold, italic, underline, bg


class Screen:
    """Cell model of pi-tui frames that also keeps each cell's SGR state: (fg, bold, italic, underline, bg)."""

    def __init__(self, columns, rows):
        self.columns, self.rows, self.row, self.col = columns, rows, 0, 0
        self.cells = [[(' ', PLAIN)] * columns for _ in range(rows)]
        self.pending, self.style = '', PLAIN

    def feed(self, data):
        data = self.pending + data
        tail = INCOMPLETE.search(data)
        self.pending, data = (data[tail.start():], data[:tail.start()]) if tail else ('', data)
        for match in TOKEN.finditer(data):
            token = match.group(0)
            if match.group(3) is not None: self.csi(match.group(1), match.group(2), match.group(3))
            elif token == '\r': self.col = 0
            elif token == '\n': self.row = min(self.rows - 1, self.row + 1)
            elif not token.startswith('\x1b') and not (len(token) == 1 and (ord(token) < 32 or token == '\x7f')): self.print(token)

    def sgr(self, params):
        fg, bold, italic, under, bg = self.style
        values = [int(v.split(':')[0] or 0) for v in (params or '0').split(';')]
        i = 0
        while i < len(values):
            v = values[i]
            if v in (38, 48):
                if i + 1 < len(values) and values[i + 1] == 2: color, i = tuple(values[i + 2:i + 5]), i + 5
                else: color, i = ('256', values[i + 2] if i + 2 < len(values) else 0), i + 3
                if v == 38: fg = color
                else: bg = color
                continue
            if v == 0: fg, bold, italic, under, bg = PLAIN
            elif v == 1: bold = 1
            elif v == 22: bold = 0
            elif v == 3: italic = 1
            elif v == 23: italic = 0
            elif v == 4: under = 1
            elif v == 24: under = 0
            elif v == 39: fg = 0
            elif v == 49: bg = 0
            elif 30 <= v <= 37 or 90 <= v <= 97: fg = ('16', v)
            i += 1
        self.style = (fg, bold, italic, under, bg)

    def csi(self, prefix, params, final):
        if prefix: return
        if final == 'm': self.sgr(params); return
        values = [int(value.split(':')[0] or 0) for value in params.split(';')]
        first = values[0] if values else 0
        if final in 'Hf':
            self.row = max(0, min(self.rows - 1, (first or 1) - 1))
            self.col = max(0, min(self.columns - 1, ((values[1] if len(values) > 1 else 0) or 1) - 1))
        elif final == 'K':
            span = range(self.columns) if first == 2 else range(self.col + 1) if first == 1 else range(self.col, self.columns)
            for col in span: self.cells[self.row][col] = (' ', PLAIN)
        elif final == 'J' and first in (2, 3):
            self.cells = [[(' ', PLAIN)] * self.columns for _ in range(self.rows)]

    def print(self, text):
        for char in text:
            if char in '\u200d\ufe0f' or unicodedata.combining(char): continue
            width = 2 if unicodedata.east_asian_width(char) in 'WF' else 1
            if self.col + width > self.columns: continue
            self.cells[self.row][self.col] = (char, self.style)
            if width == 2: self.cells[self.row][self.col + 1] = ('', self.style)
            self.col += width

    def lines(self): return [''.join(c for c, _ in row).rstrip() for row in self.cells]

    def find(self, needle):
        for r, line in enumerate(self.lines()):
            if needle in line:
                c = line.index(needle)
                return r, c
        return None

    def styles(self, needle):
        """The distinct SGR states over a visible fragment (spaces excluded)."""
        at = self.find(needle)
        if not at: return None
        r, c = at
        return sorted({style for ch, style in self.cells[r][c:c + len(needle)] if ch.strip()}, key=str)


def describe(styles):
    out = []
    for fg, bold, italic, under, bg in styles or []:
        parts = ['fg=' + ('#%02x%02x%02x' % fg if isinstance(fg, tuple) and len(fg) == 3 else str(fg or 'default'))]
        parts += [name for name, on in (('bold', bold), ('italic', italic), ('underline', under)) if on]
        if bg: parts.append('bg=' + ('#%02x%02x%02x' % bg if len(bg) == 3 else str(bg)))
        out.append(' '.join(parts))
    return out


ELEMENTS = [('heading', 'Reading check'), ('paragraph', 'Body paragraph with'), ('strong', 'strong words'),
            ('emphasis', 'emphasis words'), ('inline code', 'inline code'), ('link', 'docs link'),
            ('quote', 'Quoted guidance stays apart.'), ('bullet marker', '- First'), ('bullet text', 'First bullet'),
            ('number marker', '1. Numbered'), ('closing paragraph', 'Plain closing paragraph.'),
            ('fence code', 'const answer = "corral";'), ('after fence', 'AFTER_FENCE')]




def run(style, appearance='dark'):
    work = Path(tempfile.mkdtemp(prefix='cpr-'))
    owned, gates = [], []
    proc = None
    selector = selectors.DefaultSelector()
    log = bytearray()
    screen = Screen(120, 50)
    report = dict(style=style, appearance=appearance, frames={})
    name = f'{appearance}-{style}'
    try:
        secret = re.compile(r'API_KEY|TOKEN|SECRET|PASSWORD|CREDENTIAL', re.I)
        env = {k: v for k, v in os.environ.items() if not k.startswith(('HERDR_', 'CORRAL_', 'PI_', 'AWS_', 'ANTHROPIC', 'OPENAI', 'WSL'))
               and k not in ('DISPLAY', 'WAYLAND_DISPLAY', 'NO_COLOR', 'FORCE_COLOR') and not secret.search(k)}
        env.update(HOME=str(work / 'home'), XDG_CONFIG_HOME=str(work / 'config'), XDG_DATA_HOME=str(work / 'data'),
                   XDG_STATE_HOME=str(work / 'state'), XDG_CACHE_HOME=str(work / 'cache'), TERM='xterm-256color',
                   COLORTERM='truecolor', WT_SESSION='qa-osc52-only')
        installed = json.loads(subprocess.check_output(['bun', '--no-env-file', str(package / 'test/support/prepare-workbench.ts'), str(work)],
                                                       cwd=repo, env=env, stdin=subprocess.DEVNULL))
        # The fixture install copies only src/ and the role assets; the host also reads the theme catalog and Unicode tables.
        shutil.copytree(package / 'assets', Path(installed['assets']) / 'assets', dirs_exist_ok=True)
        prefs = work / 'data' / 'corral' / 'corral-pi' / 'preferences'
        prefs.mkdir(parents=True, exist_ok=True)
        (prefs / 'markdown.json').write_text(json.dumps(style))
        (prefs / 'appearance.json').write_text(json.dumps(appearance))
        (prefs / 'reviewCues.json').write_text(json.dumps('off'))
        held, steps_path = work / 'held.log', work / 'steps.json'
        gate_paths = [work / f'reply-gate-{part}' for part in (0, 1)]
        for path in gate_paths:
            os.mkfifo(path)
            gates.append(os.open(path, os.O_RDWR))  # Holds a writer open: the reply waits after that delta until we close it.
        steps_path.write_text(json.dumps([dict(chunks=CHUNKS, holds=dict(gates=[str(g) for g in gate_paths], mark=str(held), label='reply'))]))
        def held_at(part): return held.exists() and f'reply:{part}' in held.read_text().split()
        def release(part): os.close(gates[part]); gates[part] = None
        (work / '.corral-next').mkdir()
        (work / '.corral-next' / 'corral.toml').write_text('')
        env.update(CORRAL_NEXT_ROOT=str(work), TMPDIR=str(work), GIT_CEILING_DIRECTORIES=str(work))
        socket = work / 's.sock'
        decoder = codecs.getincrementaldecoder('utf-8')('replace')
        libc = ctypes.CDLL(None, use_errno=True)
        watch = libc.inotify_init1(os.O_NONBLOCK | os.O_CLOEXEC)
        if watch < 0 or libc.inotify_add_watch(watch, str(work).encode(), 0x100 | 0x2 | 0x8) < 0:
            raise RuntimeError('owned fixture event watch unavailable')
        owned.append(watch)
        selector.register(watch, selectors.EVENT_READ, 'fixture')
        state = dict(master=None, failure=None)

        def launch():
            """One host process on a fresh PTY; launching again resumes the same chat from its transcript."""
            nonlocal proc
            master, slave = pty.openpty()
            owned.extend([master, slave])
            fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', screen.rows, screen.columns, 0, 0))
            selector.register(master, selectors.EVENT_READ, 'terminal')
            state['master'] = master
            log.clear()
            screen.__init__(screen.columns, screen.rows)

            def setup():
                os.setsid()
                fcntl.ioctl(slave, termios.TIOCSCTTY, 0)
            # The installed launcher's command: `bun --no-env-file <install>/src/cli.ts chat …` (a dedicated chat session).
            proc = subprocess.Popen(['bun', '--no-env-file', str(Path(installed['assets']) / 'src/cli.ts'), 'chat', '--dir', 'A-1',
                                     '--socket', str(socket), '--corral', installed['corral']],
                                    cwd=work, env=env, stdin=slave, stdout=slave, stderr=slave, preexec_fn=setup)
            owned.remove(slave); os.close(slave)

        def until(predicate, reason, timeout=30):
            deadline = time.monotonic() + timeout
            while not predicate():
                remaining = deadline - time.monotonic()
                events = selector.select(remaining) if remaining > 0 else []
                if not events: raise AssertionError('Timed out: ' + reason + '\n' + '\n'.join(screen.lines()))
                for key, _ in events:
                    if key.data == 'fixture': os.read(watch, 65536); continue
                    try: chunk = os.read(key.fd, 65536)
                    except OSError as error: chunk, state['failure'] = b'', error
                    if not chunk:
                        selector.unregister(key.fd)
                        if predicate() or key.fd != state['master']: continue
                        raise AssertionError(f"Host closed the PTY ({state['failure']!r}, exit {proc.wait(timeout=10)}): {reason}")
                    log.extend(chunk); screen.feed(decoder.decode(chunk))

        def frame_done(): return log.endswith(b'\x1b[?2026l')
        def send(value): os.write(state['master'], value.encode())
        def settle(reason):
            until(frame_done, reason)
            time.sleep(0.5)  # Let any frame still in flight arrive.
            until(frame_done, reason)
        def capture(frame):
            (args.output / f'{name}-{frame}.ansi').write_bytes(bytes(log))
            (args.output / f'{name}-{frame}.txt').write_text('\n'.join(screen.lines()) + '\n')
            report['frames'][frame] = {label: describe(screen.styles(text)) for label, text in ELEMENTS if screen.find(text)}
        def reply_cells():
            """The reply's rows, left of the sidebar rail, as (character, SGR state) cells."""
            top, bottom = screen.find('Reading check')[0], screen.find('AFTER_FENCE')[0]
            return [list(row[:84]) for row in screen.cells[top:bottom + 1]]
        def quit():
            send('\x15\x04')
            until(lambda: b'\x1b[?1049l' in log, 'terminal restored')
            proc.wait(timeout=30)
            master = state['master']
            if master in selector.get_map(): selector.unregister(master)
            owned.remove(master); os.close(master)
            return proc.returncode

        launch()
        until(socket.exists, 'chat host ready')
        settle('startup frame')
        send('/fixture-script ' + str(steps_path) + '\r')
        settle('command ran')
        send('QA_READING reply please\r')
        until(lambda: held_at(0) and screen.find('Body paragraph with') is not None, 'partial reply drawn')
        settle('partial frame')
        capture('partial')
        release(0)
        # The whole prose-only portion, completed, before the fence arrives.
        until(lambda: held_at(1) and screen.find('Plain closing paragraph.') is not None, 'complete prose drawn')
        settle('prose frame')
        assert screen.find('const answer') is None and screen.find('AFTER_FENCE') is None, 'the fence must not be drawn yet'
        capture('prose')
        release(1)
        until(lambda: screen.find('AFTER_FENCE') is not None and screen.find('✓ done') is not None, 'reply settled')
        settle('final frame')
        capture('settled')
        live = reply_cells()
        # Drag across the closing body paragraph; release copies the selection (OSC 52 only here).
        r, c = screen.find('Plain closing paragraph.')
        before = len(log)
        send(f'\x1b[<0;{c + 1};{r + 1}M')
        send(f'\x1b[<32;{c + 12};{r + 1}M')
        send(f'\x1b[<32;{c + 24};{r + 1}M')
        send(f'\x1b[<0;{c + 24};{r + 1}m')
        until(lambda: b'\x1b]52;c;' in log[before:], 'copy reached the terminal as OSC 52', timeout=10)
        payload = re.search(rb'\x1b\]52;c;([A-Za-z0-9+/=]*)\x07', bytes(log[before:]))
        report['copy'] = base64.b64decode(payload.group(1)).decode() if payload else None
        report['exit'] = quit()
        # Replay: the same chat opened again draws the stored reply from its transcript.
        launch()
        until(lambda: screen.find('AFTER_FENCE') is not None, 'replayed reply drawn')
        settle('replay frame')
        capture('replay')
        replay = reply_cells()
        report['replay_matches_live'] = replay == live
        if replay != live:
            report['replay_diff'] = [dict(row=i, text=''.join(ch for ch, _ in a).rstrip(),
                                          live=describe(sorted({st for _, st in a}, key=str)),
                                          replay=describe(sorted({st for _, st in b}, key=str)))
                                     for i, (a, b) in enumerate(zip(live, replay)) if a != b]
        report['replay_exit'] = quit()
        return report
    finally:
        if proc and proc.poll() is None:
            os.killpg(proc.pid, signal.SIGTERM)
            try: proc.wait(timeout=3)
            except subprocess.TimeoutExpired: os.killpg(proc.pid, signal.SIGKILL); proc.wait()
        (args.output / f'{name}-pty.ansi').write_bytes(bytes(log))
        selector.close()
        for fd in owned + [g for g in gates if g is not None]:
            try: os.close(fd)
            except OSError: pass
        shutil.rmtree(work, ignore_errors=True)


reports = [run('colorful'), run('quiet'), run('colorful', 'catppuccin-latte'), run('quiet', 'catppuccin-latte')]
candidate = subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=repo, stdin=subprocess.DEVNULL, text=True).strip()
dirty = subprocess.check_output(['git', 'status', '--porcelain', '--', 'packages/corral-pi/src'], cwd=repo, stdin=subprocess.DEVNULL, text=True).strip()
result = dict(candidate=candidate, uncommitted_pi_changes=bool(dirty), entrypoint='src/cli.ts chat (the installed launcher command)',
              terminal='xterm-256color, COLORTERM=truecolor, 120x50 PTY; Corral Dark and Catppuccin Latte', reply=''.join(CHUNKS), reports=reports)
(args.output / 'result.json').write_text(json.dumps(result, indent=2, ensure_ascii=False))
failures = []
for r in reports:
    who, prose = f"{r['appearance']} {r['style']}", r['frames']['prose']
    if r['copy'] != 'Plain closing paragraph.': failures.append(f'{who}: copy {r["copy"]!r}')
    if not r['replay_matches_live']: failures.append(f'{who}: replay differs from the settled live reply')
    if r['exit'] or r['replay_exit']: failures.append(f'{who}: host exit {r["exit"]}/{r["replay_exit"]}')
    if len(prose['paragraph']) != 1: failures.append(f'{who}: paragraph is not one body style {prose["paragraph"]}')
    if r['style'] == 'colorful':
        for element in ('heading', 'inline code', 'link', 'quote'):
            if prose[element] == prose['paragraph']: failures.append(f'{who}: {element} reads as body text')
if failures: raise SystemExit('FAIL\n' + '\n'.join(failures))
print(json.dumps(result, indent=2, ensure_ascii=False))
