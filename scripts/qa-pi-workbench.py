#!/usr/bin/env python3
"""Drive `corral-pi run` in a private PTY with the real workbench, Git and local jobs.

The copied CLI uses a synthetic provider transport, a fixture role (to script
responses), and a fake Corral CLI. This is not engine/candidate, daemon, provider
or restart/replay evidence. Run inside the repo's isolated test-herdr subshell.
"""
import argparse
import codecs
from contextlib import ExitStack
import errno
import fcntl
import json
import os
from pathlib import Path
import pty
import re
import selectors
import shlex
import signal
import socket
import struct
import subprocess
import tempfile
import termios
import time
import unicodedata


# pi-tui uses synchronized differential writes, not one full redraw per frame.
# Model its unstyled cells (absolute cursor moves, erases and text); ignore OSC,
# SGR and input modes. Captures retain the exact terminal bytes as well.
TOKEN = re.compile(r'\x1b\[([<=>?]?)([0-9;:]*)[ -/]*([@-~])|\x1b[\]_P^].*?(?:\x07|\x1b\\)|\x1b[()].|\x1b.|[\x00-\x1f\x7f]|[^\x00-\x1f\x7f\x1b]+', re.S)
PARTIAL = re.compile(r'\x1b(?:\[[0-?]*[ -/]*|[\]_P^](?:[^\x07\x1b]|\x1b(?!\\))*\x1b?|[()])?\Z', re.S)
WORKING = re.compile(r'([⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏]) Working · [^·]+ · \d+(?:s|m \d+s|h \d+m)\b')
DRAFT = 'Keep native draft'
PROMPT = 'Reply only NATIVE_PTY_OK.'


class Screen:
    def __init__(self, columns, rows):
        self.row = self.col = self.frames = 0
        self.pending = ''
        self.cells = []
        self.resize(columns, rows)

    def resize(self, columns, rows):
        self.cells = [(line[:columns] + [' '] * columns)[:columns] for line in self.cells[:rows]]
        self.cells.extend([[' '] * columns for _ in range(rows - len(self.cells))])
        self.columns, self.rows = columns, rows
        self.row, self.col = min(self.row, rows - 1), min(self.col, columns)

    def feed(self, data):
        data = self.pending + data
        tail = PARTIAL.search(data)
        self.pending, data = (data[tail.start():], data[:tail.start()]) if tail else ('', data)
        for match in TOKEN.finditer(data):
            token = match.group()
            prefix, params, final = match.groups()
            if token == '\x1b[?2026l':
                self.frames += 1
            elif token == '\x1b[?1049h' or (not prefix and final == 'J' and params in ('2', '3')):
                self.cells = [[' '] * self.columns for _ in range(self.rows)]
            elif not prefix and final in ('H', 'f'):
                row, _, col = params.partition(';')
                self.row = min(self.rows - 1, (int(row or 0) or 1) - 1)
                self.col = min(self.columns - 1, (int(col or 0) or 1) - 1)
            elif not prefix and final == 'K':
                start, end = (0, self.columns) if params == '2' else (0, self.col + 1) if params == '1' else (self.col, self.columns)
                self.cells[self.row][start:end] = [' '] * (end - start)
            elif token == '\r':
                self.col = 0
            elif token == '\n':
                self.row = min(self.rows - 1, self.row + 1)
            elif ord(token[0]) >= 32 and token != '\x7f':
                for char in token:
                    if unicodedata.combining(char) or char == '\ufe0f':
                        if self.col:
                            lead = self.col - 1
                            if lead and self.cells[self.row][lead] == '':
                                lead -= 1
                            self.cells[self.row][lead] += char
                        continue
                    width = 2 if unicodedata.east_asian_width(char) in 'WF' else 1
                    if self.col + width <= self.columns:
                        self.cells[self.row][self.col:self.col + width] = [char] + [''] * (width - 1)
                        self.col += width

    def text(self):
        return '\n'.join(''.join(row).rstrip() for row in self.cells)


def jsonl(path):
    try:
        complete, _, _ = path.read_bytes().rpartition(b'\n')
    except FileNotFoundError:
        return []
    return [json.loads(line) for line in complete.splitlines()]


def message_text(message):
    content = message.get('content', '')
    return content if isinstance(content, str) else ''.join(part.get('text', '') for part in content if part.get('type') == 'text')


def fixture_environment(work):
    # Allowlist (not inherited credentials, Git config, herdr, Pi or Corral state).
    env = {key: os.environ[key] for key in ('PATH', 'LANG', 'LC_ALL', 'LC_CTYPE') if key in os.environ}
    for key, name in dict(HOME='home', XDG_CONFIG_HOME='config', XDG_DATA_HOME='data',
                          XDG_STATE_HOME='state', XDG_CACHE_HOME='cache', XDG_RUNTIME_DIR='xdg-run', TMPDIR='tmp').items():
        path = work / name
        path.mkdir(mode=0o700)
        env[key] = str(path)
    env.update(TERM='xterm-256color', GIT_CONFIG_NOSYSTEM='1', GIT_CONFIG_GLOBAL=os.devnull,
               GIT_AUTHOR_NAME='Native TUI fixture', GIT_AUTHOR_EMAIL='fixture@example.invalid',
               GIT_COMMITTER_NAME='Native TUI fixture', GIT_COMMITTER_EMAIL='fixture@example.invalid')
    return env


class Terminal:
    def __init__(self, output):
        self.output = output
        self.screen = Screen(140, 46)
        self.decoder = codecs.getincrementaldecoder('utf-8')('replace')
        self.log = bytearray()
        self.master = None
        self.proc = None
        self.eof = False
        self.transcript = None
        self.selector = selectors.DefaultSelector()
        self.scenes = []

    def launch(self, argv, cwd, env):
        # Defer cancellation until close() owns both the PTY and the detached child.
        prev_mask = signal.pthread_sigmask(signal.SIG_BLOCK, {signal.SIGTERM})
        try:
            self.master, slave = pty.openpty()
            try:
                fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 46, 140, 0, 0))

                def setup():
                    os.setsid()
                    fcntl.ioctl(slave, termios.TIOCSCTTY, 0)
                    signal.pthread_sigmask(signal.SIG_SETMASK, prev_mask)

                self.proc = subprocess.Popen(argv, cwd=cwd, env=env, stdin=slave, stdout=slave, stderr=slave, preexec_fn=setup)
            finally:
                os.close(slave)
            self.selector.register(self.master, selectors.EVENT_READ)
        finally:
            signal.pthread_sigmask(signal.SIG_SETMASK, prev_mask)

    def pump(self, timeout):
        for key, _ in self.selector.select(timeout):
            try:
                chunk = os.read(key.fd, 65536)
            except OSError as error:
                if error.errno != errno.EIO:
                    raise
                chunk = b''  # Linux PTY master sees EIO once its slave closes.
            if chunk:
                self.log.extend(chunk)
                self.screen.feed(self.decoder.decode(chunk))
            else:
                self.selector.unregister(key.fd)
                self.eof = True

    def until(self, predicate, reason, timeout=12, exiting=False):
        deadline = time.monotonic() + timeout
        while not predicate():
            if self.eof and not exiting:
                raise AssertionError('Host closed the PTY: ' + reason)
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise AssertionError('Timed out: ' + reason)
            # The session record and JSONL may change without a repaint. Also
            # keeps draining PTY output while waiting for filesystem facts.
            self.pump(min(remaining, 0.1))

    def send(self, data):
        if isinstance(data, str):
            data = data.encode()
        assert os.write(self.master, data) == len(data)

    def resize(self, columns, rows):
        self.screen.resize(columns, rows)
        fcntl.ioctl(self.master, termios.TIOCSWINSZ, struct.pack('HHHH', rows, columns, 0, 0))

    def frame(self, name, predicate, after=0):
        def ready():
            return self.screen.frames > after and self.log.endswith(b'\x1b[?2026l') and predicate(self.screen.text())

        self.until(ready, name)
        scene = dict(name=name, columns=self.screen.columns, rows=self.screen.rows, bytes=len(self.log))
        self.scenes.append(scene)
        (self.output / (name + '.txt')).write_text(self.screen.text() + '\n')
        (self.output / (name + '.ansi')).write_bytes(self.log)

    def release_fifo(self, path):
        def release():
            try:
                fd = os.open(path, os.O_WRONLY | os.O_NONBLOCK)
            except OSError as error:
                if error.errno == errno.ENXIO:
                    return False
                raise
            try:
                os.write(fd, b'go\n')
            finally:
                os.close(fd)
            return True

        self.until(release, 'owned FIFO reader: ' + path.name)

    def close(self):
        try:
            if self.proc and self.proc.poll() is None:
                # Only our child PTY process group. Detached jobs use the host's
                # lifeline: EOF kills their own group even on forced host exit.
                for sig in (signal.SIGTERM, signal.SIGKILL):
                    try:
                        os.killpg(self.proc.pid, sig)
                    except ProcessLookupError:
                        pass
                    try:
                        self.proc.wait(timeout=3)
                        break
                    except subprocess.TimeoutExpired:
                        if sig == signal.SIGKILL:
                            raise
        finally:
            self.selector.close()
            if self.master is not None:
                os.close(self.master)
            (self.output / 'pty-final.ansi').write_bytes(self.log)
            (self.output / 'pty-final.txt').write_text(self.screen.text() + '\n')
            if self.transcript is not None and self.transcript.exists():
                (self.output / 'session.jsonl').write_bytes(self.transcript.read_bytes())


def proof(work, terminal, activity_only):
    repo = Path(__file__).resolve().parents[1]
    env = fixture_environment(work)
    install = json.loads(subprocess.check_output(['bun', '--no-env-file',
        str(repo / 'packages/corral-pi/test/support/prepare-workbench.ts'), str(work)], cwd=work, env=env, stdin=subprocess.DEVNULL))
    checkout = work / 'checkout'
    checkout.mkdir()

    def git(*args):
        subprocess.run(['git', '-c', 'core.hooksPath=/dev/null', *args], cwd=checkout, env=env, stdin=subprocess.DEVNULL, check=True)

    git('init', '-q')
    candidate, other = checkout / 'notification.ts', checkout / 'other.ts'
    candidate.write_text('export const quietHours = false;\n')
    other.write_text('export const localNoise = false;\n')
    git('add', 'notification.ts', 'other.ts')
    git('commit', '-qm', 'fixture base')
    candidate.write_text('export const quietHours = true;\n')
    other.write_text('export const localNoise = true;\n')
    for name in ('monitor-gate', 'exit-gate', 'indicator-gate', 'quit-gate'):
        os.mkfifo(work / name, mode=0o600)
    profile = work / 'profile.json'
    profile.write_text(json.dumps(dict(v=1, name='fixture', extends=None, harness='pi', kind='pi', model=None, effort=None,
        mode=None, args=[], fallback=None, service_tier=None, description=None, digest='1' * 64,
        config=dict(name='fixture', mcp=dict(servers={}), delegation=None,
                    bash_rules=dict(allow=[], ask=['*permission-sentinel*'], deny=[], default='allow'),
                    background_shell=dict(max_jobs=2, max_output_bytes=8192, max_runtime_secs=60, wait_ms=0)))))
    run = work / 'run' / 'R1'
    run.parent.mkdir(mode=0o700, exist_ok=True)
    socket_path = work / 'session.sock'
    env.update(CORRAL_ACTOR='agent', CORRAL_TASK='T-001', CORRAL_RUN='R1')
    terminal.launch(['bun', '--no-env-file', str(Path(install['assets']) / 'src/cli.ts'), 'run', '--dir', str(run),
                     '--socket', str(socket_path), '--profile-file', str(profile), '--project', 'demo',
                     '--corral', install['corral'], '--model', 'openai-codex/gpt-6.1-sol', '--no-fallback'], checkout, env)
    send, until, frame = terminal.send, terminal.until, terminal.frame
    frame('chat-start', lambda s: 'corral / T-001 · R1' in s and re.search(r'^  WORKER\b.*ctx', s, re.M)
          and 'Waiting for corral' in s and '╭─ Message' in s and b'\x1b[?1049h' in terminal.log)
    record_path = run / 'session.json'
    record = json.loads(record_path.read_text())
    assert (record['id'], record['role'], record['worktree'], record['socket'], record['pid']) == (
        'T-001/R1', 'worker', str(checkout), str(socket_path), terminal.proc.pid), record
    assert socket_path.is_socket()
    transcript = Path(record['sessionFile'])
    assert transcript.parent == run / 'sessions'
    (terminal.output / 'session-record.json').write_bytes(record_path.read_bytes())
    terminal.transcript = transcript

    def facts(kind):
        return [entry['data'] for entry in jsonl(transcript) if entry.get('customType') == kind and entry.get('type') == 'custom']

    def turns():
        return [mark for mark in facts('corral_mark') if mark['kind'] == 'turn_end']

    def messages(role):
        return [entry['message'] for entry in jsonl(transcript) if entry.get('type') == 'message' and entry['message'].get('role') == role]

    def scripted_prompt(steps, prompt):
        script = work / 'provider-steps.json'
        script.write_text(json.dumps(steps))
        send(f'/fixture-script {script}\r')
        send(prompt + '\r')

    send(PROMPT + '\r')
    # Look for the assistant's standalone line, not the identical token in the owner's prompt.
    frame('conversation', lambda s: PROMPT in s and re.search(r'^ +NATIVE_PTY_OK\s*(?:│|$)', s, re.M) and len(turns()) == 1)
    assert [message_text(m) for m in messages('user')] == [PROMPT]
    assert [message_text(m) for m in messages('assistant')] == ['NATIVE_PTY_OK']

    held = work / 'indicator-held.log'
    scripted_prompt([dict(chunks=['INDICATOR_HELD', ' INDICATOR_RELEASED'],
        hold=dict(gate=str(work / 'indicator-gate'), mark=str(held), label='indicator'))], 'Hold the reply.')

    def composer(s):
        return next((row for row in s.splitlines() if '╭─ Message' in row), '')

    def spinner(s):
        return WORKING.search(composer(s))

    frame('indicator-working', lambda s: held.exists() and 'INDICATOR_HELD' in s and spinner(s) and len(turns()) == 1)
    first = spinner(terminal.screen.text()).group(1)
    frame('indicator-moving', lambda s: (motion := spinner(s)) and motion.group(1) != first,
          after=terminal.screen.frames)
    terminal.release_fifo(work / 'indicator-gate')
    frame('indicator-done', lambda s: 'INDICATOR_HELD INDICATOR_RELEASED' in s and '✓ done ·' in composer(s)
          and re.search(r'^ +✓ done · .*\b\d{2}:\d{2}\b', s, re.M) and len(turns()) == 2 and turns()[-1]['reason'] == 'done')
    frame('indicator-idle', lambda s: re.fullmatch(r'\s*╭─ Message ─+╮', composer(s)) and 'Idle' in s.splitlines()[0])

    def draft(s):
        return any('›' in row and DRAFT in row for row in s.splitlines())

    send(DRAFT)
    frame('draft-chat', draft)
    if not activity_only:
        send(b'\x1b[18~')  # F7; the engine's canonical candidate is deliberately not supplied.
        frame('changes-open', lambda s: 'keys → Changes' in s and draft(s))
        for _ in range(5):
            comparison = re.compile(r'(candidate|since session|working tree|unstaged|staged) ▾')
            selected = comparison.search(terminal.screen.text())
            if selected and selected[1] == 'working tree':
                break
            send('c')
            until(lambda: (label := comparison.search(terminal.screen.text())) and (not selected or label[1] != selected[1]),
                  'Changes comparison after c')
        frame('changes-wide', lambda s: all(token in s for token in ('working tree ▾', 'notification.ts', 'other.ts', 'quietHours = true;')) and draft(s))
        send(b'\x1bOR')  # F3
        frame('search-open', lambda s: 'Filter changed paths' in s)
        opened = time.monotonic()
        send('notification')
        frame('search-input', lambda s: 'Filter changed paths' in s and '› notification' in s)
        # The native card rejects Enter for 400 ms after opening.
        until(lambda: time.monotonic() - opened >= 0.4, 'native dialog opening guard')
        send('\r')
        frame('search', lambda s: '/notification' in s and 'notification.ts' in s and 'other.ts' not in s and draft(s))
        candidate.write_text('export const quietHours = "updated";\n')
        frame('changes-stale', lambda s: 'New diff available' in s and 'quietHours = true;' in s and '"updated"' not in s and draft(s))
        send('r')
        frame('changes-refreshed', lambda s: 'quietHours = "updated";' in s and 'quietHours = true;' not in s
              and 'New diff available' not in s and draft(s))
        send('a')
        frame('ask-hunk', lambda s: 'Please review "notification.ts"' in s
              and '> +export const quietHours = "updated";' in s and draft(s))
        assert len(turns()) == len(messages('user')) == 2, 'Changes/search/hunk actions must not send a prompt'
        send(b'\t')
        frame('draft-refocused', lambda s: draft(s) and 'working tree ▾' in s and 'keys → Changes' not in s)
        send('EDITOR_FOCUS_TOKEN')
        frame('draft-edited', lambda s: 'EDITOR_FOCUS_TOKEN' in s and draft(s) and 'working tree ▾' in s)
        send(b'\x03')  # Pi clear: Ctrl+U would clear only the current line of the hunk.
        until(lambda: DRAFT not in terminal.screen.text() and 'Please review' not in terminal.screen.text(), 'clear multi-line draft')
        send(DRAFT)
        frame('draft-retyped', draft)
        for name, columns, rows in [('changes-narrow', 80, 34), ('changes-small', 52, 24), ('changes-restored', 140, 46)]:
            mark = terminal.screen.frames
            terminal.resize(columns, rows)
            role = 'WRK' if columns < 64 else 'WORKER'
            frame(name, lambda s: draft(s) and 'working tree ▾' in s and re.search(rf'^  {role}\b', s, re.M), after=mark)
    send(b'\x1b[20~')  # F9 returns to the real composer.
    frame('chat-return', lambda s: 'INDICATOR_HELD INDICATOR_RELEASED' in s and draft(s))
    assert len(turns()) == len(messages('user')) == 2, 'the draft was sent instead of retained'
    send(b'\x15')

    # The offline provider requests real jobs; no fake CLI runs the command or knows its result.
    command = "printf 'BUILD_WAIT\\n'\nIFS= read -r ready < " + shlex.quote(str(work / 'monitor-gate')) + (
        "\nprintf 'MONITOR_READY\\n'\nIFS= read -r done < " + shlex.quote(str(work / 'exit-gate')) + '\nexit 7')

    def call(call_id, name, **arguments):
        return dict(toolCalls=[dict(callId=call_id, name=name, arguments=arguments)])

    def job_started(call_id):
        result = next(m for m in messages('toolResult') if m['toolCallId'].split('|', 1)[0] == call_id)
        assert not result['isError'] and result['details']['state'] == 'running', result
        details = result['details']
        assert re.fullmatch(r'j[0-9a-f-]+', details['job'])
        assert Path(details['output_file']) == run / 'runtime' / 'jobs' / (details['job'] + '.log')
        return details['job'], Path(details['output_file'])

    scripted_prompt([call('background-start', 'job_start', command=command), dict(text='BACKGROUND_STARTED')],
                    'Start the owned background scenario.')
    until(lambda: len(turns()) == 3, 'background start turn finished')
    job, job_log = job_started('background-start')
    until(lambda: job_log.read_text() == 'BUILD_WAIT\n', 'job writes the first line before its monitor is armed')
    scripted_prompt([call('background-monitor', 'corral_job_monitor', job=job, on='line', pattern='^MONITOR_READY$', timeout_secs=45),
                     dict(text='MONITOR_ARMED')], 'Watch the owned job.')
    until(lambda: len(turns()) == 4 and any(f['job'] == job and f['on'] == 'line' and not f.get('result')
                                         for f in facts('corral_command_monitor')), 'session journal records the armed line monitor')
    send(b'\x1b[19~')  # F8 Agents; its initial Open-an-agent row precedes Commands.
    frame('activity-open', lambda s: all(t in s for t in ('keys → Agents', 'Commands', 'BUILD_WAIT')))
    send('j')
    frame('activity-running', lambda s: all(t in s for t in ('Commands', 'BUILD_WAIT', '/^MONITOR_READY$/ armed')))
    send('\r')
    frame('job-output', lambda s: all(t in s for t in ('‹ Agents', 'following tail', 'BUILD_WAIT')))
    terminal.release_fifo(work / 'monitor-gate')
    frame('job-output-matched', lambda s: '‹ Agents' in s and re.search(r'\b2 │ MONITOR_READY +│', s))
    until(lambda: any(f['job'] == job and f.get('result') == 'matched: MONITOR_READY' and f['delivered']
                      for f in facts('corral_command_monitor')) and len(turns()) == 5, 'journaled monitor match and agent wake')
    send(b'\x1b')
    frame('activity-return', lambda s: 'Commands' in s and 'keys → Agents' in s and '‹ Agents' not in s)
    terminal.release_fifo(work / 'exit-gate')
    frame('activity-exited', lambda s: 'Commands' in s and 'exit 7' in s)
    until(lambda: any(f['job'] == job and f.get('delivery') == 'notice' and f['consumed']
                       and f['result']['exit_code'] == 7 and f['result']['group_clear']
                       for f in facts('corral_command')) and len(turns()) == 6, 'journaled process outcome and completion wake')
    assert job_log.read_text() == 'BUILD_WAIT\nMONITOR_READY\n'
    send(b'\x1b[20~')
    frame('failed-row', lambda s: f'✓ job {job} printed the watched line: MONITOR_READY' in s and f'✗ job {job} exited 7' in s
          and re.search(r'✗ bash .*BUILD_WAIT.*· exit 7\b', s))

    # Default-No is a real bash-rule path, not a fixture confirm dialog. Esc only
    # closes the card; production /questions cancel records cancellation.
    cooked = 'printf forbidden > permission-sentinel'
    sentinel = checkout / 'permission-sentinel'
    scripted_prompt([call('permission', 'job_start', command=cooked), dict(text='PERMISSION_PROBED')], 'Probe the shell permission.')
    frame('permission-waiting', lambda s: 'An owner question is waiting' in s and 'Allow this job_start command once?' in s
          and len(turns()) == 7 and len(facts('corral_owner_question')) == 1)
    question, = facts('corral_owner_question')
    assert question['status'] == 'pending' and question['tool'] == 'bash' and cooked in question['questions'][0]['question']
    assert not sentinel.exists()
    assert any(m.get('isError') and 'Waiting for owner approval ' + question['id'] in message_text(m) and 'nothing ran' in message_text(m)
               for m in messages('toolResult'))
    send(f'/questions {question["id"]}\r')
    frame('permission', lambda s: 'Allow this job_start command once?' in s and cooked in s and 'deny' in s and 'allow' in s)
    send(b'\x1b')
    frame('permission-dismissed', lambda s: 'An owner question is waiting' in s and '╭─ Message' in s)
    assert facts('corral_owner_question') == [question] and not sentinel.exists(), 'Esc must not answer or authorize'
    send(f'/questions cancel {question["id"]}\r')
    frame('permission-cancelled', lambda s: 'An owner question is waiting' not in s and '╭─ Message' in s
          and facts('corral_owner_question')[-1]['status'] == 'cancelled')
    assert not sentinel.exists() and {f['job'] for f in facts('corral_command')} == {job}

    # Leave a second command held at a FIFO across Ctrl+D to prove host teardown.
    scripted_prompt([call('quit-job', 'job_start', command="printf 'QUIT_HELD\\n'\nIFS= read -r done < "
                           + shlex.quote(str(work / 'quit-gate'))), dict(text='QUIT_JOB_STARTED')], 'Hold a job while quitting.')
    until(lambda: len(turns()) == 8, 'quit job start turn finished')
    quit_job, quit_log = job_started('quit-job')
    frame('quit-with-live-job', lambda s: 'QUIT_JOB_STARTED' in s and quit_log.read_text() == 'QUIT_HELD\n')
    send(b'\x04')
    until(lambda: terminal.eof and terminal.proc.poll() is not None, 'clean terminal/process exit', timeout=30, exiting=True)
    assert terminal.proc.returncode == 0 and b'\x1b[?1049l' in terminal.log, 'host did not exit cleanly and restore the terminal'
    result = next(f['result'] for f in reversed(facts('corral_command')) if f['job'] == quit_job and f.get('result'))
    assert result['state'] == 'exited' and result['termination'] == 'host_stopped' and result['group_clear'], result
    # InteractiveMode can exit without unlinking the socket inode; ensure nobody is listening.
    with socket.socket(socket.AF_UNIX) as client:
        client.settimeout(1)
        assert client.connect_ex(str(socket_path)) in (errno.ENOENT, errno.ECONNREFUSED), 'session socket still accepts connections'
    (terminal.output / 'pty-session.ansi').write_bytes(terminal.log)
    return dict(status='PASS', production_entrypoint='packages/corral-pi/src/cli.ts run',
        fixtures=['offline synthetic provider with scripted replies and tool calls', 'fixture role commands', 'fake Corral CLI'],
        checks=['worker Chat and session identity, exact local Pi user/assistant records', 'animated held reply, done then idle, journaled turn end',
                'editor draft not submitted by view changes', 'real background job log, line monitor delivery and completion wake in Pi JSONL',
                'Agents view and live command page; failed command row and quiet exit-7 notice',
                'real worker shell approval is deferred, Esc does not answer it, explicit cancellation does not start a job',
                'normal exit restores the terminal, stops the live job group and leaves no listening socket'] + ([] if activity_only else [
                'real working-tree diff, F3 filters two changed paths, external edit retained until r',
                'hunk appended without submitting, Tab and 140→80→52→140 draft continuity']),
        not_proved=['real Corral backend, canonical candidate/proof or board state', 'provider credentials or network transport',
                    'old binding/generation protocol, socket RPC, restart/replay or daemon delivery',
                    'permission grants or behavior outside the shown worker policy', 'actual herdr-pane or general terminal compatibility'],
        frames=terminal.scenes)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('output', type=Path)
    parser.add_argument('--activity-only', action='store_true', help='Skip the local Changes view assertions')
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    result_path = args.output / 'result.json'
    result_path.unlink(missing_ok=True)
    cancelling = False

    def interrupted(signum, _frame):
        nonlocal cancelling
        if not cancelling:
            cancelling = True  # Further TERM signals cannot interrupt cleanup.
            raise SystemExit(128 + signum)

    signal.signal(signal.SIGTERM, interrupted)
    with ExitStack() as cleanup:
        try:
            # TemporaryDirectory must own its path before TERM can unwind the driver.
            prev_mask = signal.pthread_sigmask(signal.SIG_BLOCK, {signal.SIGTERM})
            try:
                temporary = cleanup.enter_context(tempfile.TemporaryDirectory(prefix='cpn-', dir='/tmp'))
                terminal = Terminal(args.output)
                cleanup.callback(terminal.close)
            finally:
                signal.pthread_sigmask(signal.SIG_SETMASK, prev_mask)
            result = proof(Path(temporary), terminal, args.activity_only)
        finally:
            cancelling = True  # Also protect normal teardown before ExitStack closes both resources.
    rendered = json.dumps(result, indent=2) + '\n'
    result_path.write_text(rendered)
    print(rendered, end='')


if __name__ == '__main__':
    main()
