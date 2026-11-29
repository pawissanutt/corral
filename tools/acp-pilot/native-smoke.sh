#!/usr/bin/env bash
# Uses an already-installed, authenticated agy; no install, login, or Corral session claim.
set -euo pipefail
usage() { echo 'usage: bash native-smoke.sh --live (may consume inference quota)' >&2; }
case "${1:-}" in
  -h|--help) usage; exit 0;;
  --live) if (( $# != 1 )); then usage; exit 2; fi;;
  *) usage; exit 2;;
esac
pilot=$(cd -- "$(dirname -- "$0")" && pwd -P)
# Do not inherit a bound task, app/daemon address, or Corral harness pointer.
unset CORRAL "${!CORRAL_@}"
# Keep all output from agy private to the verifier, not even in a temporary log.
exec python3 -IB - "$pilot/../../skills/external/corral/SKILL.md" <<'PY'
import json
import os
from pathlib import Path
import selectors
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import uuid


class SmokeFailure(Exception):
    pass


def require(condition, reason):
    if not condition:
        raise SmokeFailure(reason)


def capture(argv, cwd, seconds):
    deadline = time.monotonic() + seconds
    output = bytearray()
    with subprocess.Popen(argv, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                          stdin=subprocess.DEVNULL, start_new_session=True) as proc:
        try:
            with selectors.DefaultSelector() as ready:
                ready.register(proc.stdout, selectors.EVENT_READ)
                while True:
                    remaining = deadline - time.monotonic()
                    if remaining <= 0 or not ready.select(remaining):
                        raise SmokeFailure('command timed out')
                    chunk = os.read(proc.stdout.fileno(), 65536)
                    if not chunk:
                        break
                    output.extend(chunk)
                    require(len(output) <= 1024 * 1024, 'command output exceeded the limit')
            status = proc.wait(timeout=max(0, deadline - time.monotonic()))
        except BaseException:
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            raise
    require(status == 0, f'command exited with status {status}; details omitted')
    return bytes(output)


def interrupted(_signum, _frame):
    raise SmokeFailure('interrupted')


signal.signal(signal.SIGINT, interrupted)
signal.signal(signal.SIGTERM, interrupted)
stage = 'preflight'
try:
    require(shutil.which('agy') and shutil.which('corral-next'), 'agy and corral-next must already be on PATH')
    with tempfile.TemporaryDirectory(prefix='corral-native-smoke-') as scratch:
        root = Path(scratch).resolve()
        board, project = root / 'board', root / 'project'
        board.mkdir()
        skill = project / '.agents/skills/corral/SKILL.md'
        skill.parent.mkdir(parents=True)
        shutil.copyfile(sys.argv[1], skill)
        task = 'T-001'
        title = 'CORRAL-NATIVE-' + uuid.uuid4().hex
        report_title = 'Native skill smoke report'
        report = project / 'smoke-report.md'
        expected = f'# Synthetic smoke report\n\nFixture nonce: {uuid.uuid4().hex}\n'.encode('ascii')
        report.write_bytes(expected)

        def cli(*args):
            return capture(['corral-next', '--root', str(board), *args], board, 20)

        def agy(prompt):
            return capture(['agy', '--sandbox', '-p', '/corral ' + prompt], project, 150)

        def show():
            return json.loads(cli('--json', 'show', task))

        def artifacts():
            return json.loads(cli('--json', 'artifact', 'list'))

        stage = 'fixture setup'
        cli('init', '--first-id', '1')
        cli('new', title)
        before = show()
        require(isinstance(before, dict) and isinstance(before.get('task'), dict) and
                before['task'].get('title') == title and before.get('runs') == [] and artifacts() == [],
                'unexpected initial board state')

        stage = 'native skill read'
        reply = agy(f'Read task {task} in the initialized Corral workspace {board}. '
                    'Reply with the exact task title. Do not modify the board.')
        require(title.encode('ascii') in reply, 'response did not contain the fresh task title')
        require(show() == before and artifacts() == [], 'read changed the fixture task or attached an artifact')
        print('PASS: native agy returned the fresh task title; no task or artifact change.', flush=True)

        stage = 'native skill attachment'
        agy(f'I authorize only this write: attach the exact file {report} as a report artifact to task '
            f'{task} in the initialized Corral workspace {board}, titled "{report_title}". '
            'Do not change the file or otherwise modify the board, and do not claim or submit a task.')
        records = artifacts()
        require(isinstance(records, list) and len(records) == 1 and isinstance(records[0], dict),
                'expected exactly one artifact on the disposable board')
        artifact = records[0]
        require(artifact.get('task') == task and artifact.get('id') == 1 and artifact.get('kind') == 'report'
                and artifact.get('title') == report_title and artifact.get('run') is None,
                'attachment destination, type, title, or unbound state did not match')
        require(report.read_bytes() == expected and cli('artifact', 'show', f'{task}:1') == expected,
                'report file or retrieved artifact bytes did not match the original')
        after = show()
        require(isinstance(after, dict) and isinstance(after.get('task'), dict) and
                after['task'].get('status') == before['task'].get('status') and after.get('runs') == [],
                'unexpected task lifecycle change')
        print('PASS: one unbound report (T-001:1); independently retrieved bytes matched the original.', flush=True)
except SmokeFailure as error:
    sys.exit(f'FAIL: {stage}: {error}')
except (OSError, ValueError, RecursionError, subprocess.TimeoutExpired):
    sys.exit(f'FAIL: {stage}: local I/O, format, or timeout error; details omitted')
PY
