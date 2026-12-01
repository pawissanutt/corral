#!/usr/bin/env python3
"""Deterministic v2 launcher peer; never invokes Git or any provider."""
import json
import os
from pathlib import Path
import socket
import stat
import sys

assert sys.argv[1:3] == ['acp-host', '--spec'] and len(sys.argv) == 6 and sys.argv[4] == '--profile-file'
spec_path = Path(sys.argv[3])
assert spec_path.is_absolute() and stat.S_IMODE(spec_path.stat().st_mode) == 0o600
assert stat.S_IMODE(spec_path.parent.stat().st_mode) == 0o700
spec = json.loads(spec_path.read_text())
sid, checkout = spec['sessionId'], spec['checkout']
assert spec['version'] == 1 and spec['interaction'] == 'attended' and spec['role'] in ('build', 'code')
profile_path = Path(sys.argv[5])
assert profile_path == spec_path.parent / 'profile.json' and stat.S_IMODE(profile_path.stat().st_mode) == 0o600
profile = json.loads(profile_path.read_text())
assert profile['kind'] == 'acp' and profile['name'] == spec['profile']
assert profile['mode'] == (None if sid == 'B-default' else 'saved-mode')
assert spec['profile'] == 'fake-profile' and spec['harness'] == 'fake'
assert spec['argv'] == ['not-started', '$untouched;*', '']
assert spec['options'] == ({'model': 'native-model'} if sid == 'B-default' else {
    'model': 'native-model', 'mode': 'override-mode', 'effort': 'opaque-effort'})
assert 'binding' not in spec
assert os.environ['CORRAL_NEXT_ROOT'] == checkout['workspace']
assert all(name not in os.environ for name in ('CORRAL_TASK', 'CORRAL_RUN', 'CORRAL_ACTOR', 'CORRAL_FRESH'))
repo = Path(spec['cwd'])
assert Path.cwd() == repo

if sid == 'B-failed':
    print('corral-pi: ACP requested option not advertised', file=sys.stderr)
    print('corral-pi: arbitrary peer diagnostic must not leak', file=sys.stderr)
    sys.exit(2)

name = 'my-build'
cwd = repo if checkout['here'] else repo / '.worktrees' / f'build-{name}'
if sid == 'B-wrongcwd':
    cwd = repo / 'not-the-approved-checkout'
cwd.mkdir(parents=True, exist_ok=True)

identity = dict(harness='acp', profile=spec['profile'], role=spec['role'], session_id=sid,
                pid=os.getpid(), instance_id=spec['instanceId'], generation=spec['instanceId'], cwd=str(cwd))
if sid == 'B-wrongnonce':
    identity.update(instance_id='old-instance', generation='old-instance')
if sid == 'B-wrongpid':
    identity.update(pid=os.getpid()+1)


def write_private(name, obj):
    with os.fdopen(os.open(Path(spec['dir']) / name, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), 'w') as out:
        json.dump(obj, out)


write_private('acp-host.json', dict(identity, version=1, socket=spec['socket'],
                                   status='starting' if sid == 'B-notready' else 'ready'))
write_private('session.json', dict(version=1, id=sid, name=name, harness='acp', harnessProfile=spec['profile'],
                                   role=spec['role'], pid=identity['pid'], instanceId=identity['instance_id'],
                                   workspaceRoot=checkout['workspace'], repoRoot=str(repo),
                                   cwd=str(cwd), worktree=str(cwd), socket=spec['socket'],
                                   here=checkout['here'], trustedCode=spec['role'] == 'code',
                                   project=checkout.get('project'), repository=True, base='a' * 40,
                                   branch='main' if checkout['here'] else f'build/{name}'))
with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as srv:
    srv.settimeout(10)
    srv.bind(spec['socket'])
    srv.listen()
    while True:
        conn, _ = srv.accept()
        with conn, conn.makefile() as inp:
            req = json.loads(inp.readline())
            shutting_down = req['command'] == 'shutdown'
            assert shutting_down or req['command'] == 'hello'
            result = {'shutting_down': True} if shutting_down else dict(identity, protocol=2)
            conn.sendall((json.dumps(dict(version=2, id=req['id'], ok=True, result=result)) + '\n').encode())
        if shutting_down:
            break
