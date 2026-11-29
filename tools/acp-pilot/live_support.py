"""Shared Linux disposable-board support for owner-approved real ACP acceptance."""

from contextlib import contextmanager
import ctypes
from importlib.util import module_from_spec, spec_from_file_location
import os
from pathlib import Path
import re
import shlex
import signal
import subprocess
import sys
import tempfile
import time


sys.dont_write_bytecode = True
_spec = spec_from_file_location("interactive_smoke", Path(__file__).with_name("interactive-smoke.py"))
smoke = module_from_spec(_spec)
_spec.loader.exec_module(smoke)
check, command = smoke.check, smoke.command
PROVIDERS = {"agy": ("acp", "--sandbox"), "opencode": ("acp",)}
PROBE_REASONS = frozenset({
    "invalid_spec", "startup_timeout", "startup_failed", "agent_rejected", "protocol_version",
    "invalid_session_identity", "option_not_advertised", "option_unverified", "transport_lost",
    "cleanup_unconfirmed", "host_unavailable", "host_timeout", "host_output_invalid",
    "mode_withdrawn", "model_withdrawn", "effort_withdrawn",
})


class Blocked(Exception):
    """An acceptance stage could not be demonstrated; report only a redacted reason."""


class FixtureDeadline(Exception):
    pass


class Stages:
    def __init__(self):
        self.incomplete = False

    def skip(self, label, reason):
        self.incomplete = True
        print(f"NOT RUN {label}: {reason}", flush=True)

    def run(self, label, action):
        # `action` returns evidence in memory. Never render its return value.
        try:
            result = action()
        except Blocked as error:
            self.incomplete = True
            print(f"BLOCKED {label}: {error}", flush=True)
        except smoke.SmokeError as error:
            self.incomplete = True
            print(f"FAIL {label}: {error}", flush=True)
        except smoke.LOCAL_ERRORS as error:
            self.incomplete = True
            print(f"FAIL {label}: local I/O or invalid app reply ({type(error).__name__})", flush=True)
        else:
            print(f"PASS {label}", flush=True)
            return result
        return None


def add_live_args(parser, provider):
    """Use provider=None when a separate positional argument selects the provider."""
    parser.add_argument("--allow-live-provider", action="store_true", help=(
        "acknowledge paid/network turns and trust the preauthenticated provider with this user's "
        "native HOME/XDG (use a disposable account); this is not a security sandbox"))
    for binary in ("corral-next", "corrald-next", "corral-pi"):
        parser.add_argument(f"--{binary}", required=True, type=smoke.executable,
                            help="absolute path to the trusted installed candidate executable")
    for name in ([provider] if provider else PROVIDERS):
        parser.add_argument(f"--{name}", required=bool(provider), type=smoke.executable,
                            help="absolute path to the trusted installed provider executable")


def wait_for(read, label, timeout=smoke.TIMEOUT):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        result = read()
        if result is not None:
            return result
        time.sleep(0.12)
    raise Blocked(f"{label}: deadline exceeded; acceptance unverified")


def probe(owner, profile):
    reply = owner.rpc("harness.acp.probe", {"profile": profile}, timeout=45)
    check(reply["profile"] == profile and bool(reply["probed_at"]), "probe identity did not match saved profile")
    outcome = reply["outcome"]
    if outcome["status"] != "ok":
        reason = outcome.get("reason")
        reason = reason if isinstance(reason, str) and reason in PROBE_REASONS else "unknown"
        raise Blocked(f"probe unsuccessful ({reason}); provider login and real turns unverified")
    return outcome["settings"]


def _auth_paths():
    # Only native configuration directory paths. No token environment, secret
    # file checks, DBus/desktop auth, copying, or reusable auth artifacts.
    home = os.environ.get("HOME", "")
    check(Path(home).is_absolute() and Path(home).is_dir(), "provider requires an existing absolute native HOME")
    keys = ("XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME")
    result = {key: os.environ[key] for key in keys if os.environ.get(key)}
    check(all(Path(value).is_absolute() for value in result.values()), "native XDG paths must be absolute")
    return {"HOME": home, **result}


def _terminate(daemon):
    if daemon is None or daemon.poll() is not None:
        return False
    daemon.terminate()
    try:
        daemon.wait(timeout=3)
    except subprocess.TimeoutExpired:
        daemon.kill()
        daemon.wait(timeout=3)
    return True


class Fixture:
    def __init__(self, root, args):
        self.root, self.args = root, args
        self.daemon = self.device = None
        self.sessions = set()
        self._agents = {}
        self._auth_paths = _auth_paths()
        self.board, self.repo, self.env, self.endpoint = smoke.prepare(root, args)
        # Worker tools find the same candidate CLI via the private PATH, but
        # even commands called by the provider do not need its native HOME/XDG.
        # Rebuild the CLI env, carrying just the controlled run binding across.
        bin_dir = root / "bin"
        cli_env = " ".join(shlex.quote(f"{k}={v}") for k, v in self.env.items())
        binding = " ".join('${' + k + '+"' + k + '=$' + k + '"}'
                           for k in ("CORRAL_NEXT_ROOT", "CORRAL_TASK", "CORRAL_RUN", "CORRAL_ACTOR"))
        cli = shlex.quote(str(Path(args.corral_next).resolve(strict=True)))
        _shim(bin_dir / "corral-next", f'exec /usr/bin/env -i {cli_env} {binding} {cli} "$@"\n')
        check(Path("/usr/bin/env").is_file(), "Linux env utility unavailable")
        host = Path(args.corral_pi).resolve(strict=True)
        version = command([host, "--version"], self.board, self.env, "installed candidate host version").strip()
        check(re.fullmatch(r"corral-pi pi [0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9a-zA-Z.-]+)? bun "
                           r"[0-9]+\.[0-9]+\.[0-9]+(?:[-+][0-9a-zA-Z.-]+)?", version),
              "expected installed Bun corral-pi host version banner")
        self.host_version = version
        _shim(bin_dir / "corral-pi", "case ${1-} in acp-host|acp-probe) ;; *) exit 97;; esac\n"
              f"exec {shlex.quote(str(host))} \"$@\"\n")

    def agent_argv(self, provider):
        args = PROVIDERS[provider]
        if provider not in self._agents:
            path = getattr(self.args, provider, None)
            check(path is not None, "selected installed provider path was not supplied")
            executable = Path(path).resolve(strict=True)
            check(executable.name not in {"corral-next", "corrald-next", "corral-pi"},
                  "provider path unexpectedly resolves to a Corral binary")
            shim = self.root / "bin" / provider
            checks = " && ".join([f'[ "$#" = {len(args)} ]', *(
                f'[ "${{{i}-}}" = {shlex.quote(arg)} ]' for i, arg in enumerate(args, 1))])
            unset = "unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME XDG_STATE_HOME CORRAL_NEXT_BIN\n"
            assignments = "".join(f"export {key}={shlex.quote(value)}\n" for key, value in self._auth_paths.items())
            _shim(shim, f"{checks} || exit 97\n{unset}{assignments}"
                  f"exec {shlex.quote(str(executable))} \"$@\"\n")
            self._agents[provider] = (str(shim), *args)
        return list(self._agents[provider])

    def cli(self, *argv):
        return command([self.args.corral_next, "--root", self.board, *argv], self.board, self.env, "fixture CLI")

    def start(self):
        check(self.daemon is None, "fixture daemon already started")
        # A clean stop should remove the previous socket. Never accept a stale
        # pathname as evidence of readiness for the new process.
        check(not self.endpoint.exists(), "unexpected preexisting fixture socket")
        self.daemon = subprocess.Popen([self.args.corrald_next, "--root", self.board, "run"],
                                       cwd=self.board, env=self.env, stdin=subprocess.DEVNULL,
                                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                       start_new_session=True)
        smoke.wait_socket(self.endpoint, self.daemon)

    @contextmanager
    def owner(self):
        with smoke.Client(self.endpoint) as conn:
            self.device = conn.owner(self.device)
            yield conn

    def _stop(self):
        with self.owner() as owner:
            owner.rpc("daemon.stop", {"drain": True}, timeout=8)
        check(self.daemon.wait(timeout=12) == 0, "fixture daemon exit was not clean")
        self.daemon = None

    def restart(self):
        self._stop()  # Stops the daemon, not the separately owned ACP hosts.
        self.start()

    def track(self, session):
        self.sessions.add(session)
        return session

    def forget(self, session):
        self.sessions.discard(session)

    def close(self):
        if self.daemon is None:
            return True
        if self.daemon.poll() is not None:
            return False  # It exited before an acknowledged fixture shutdown.
        for session in sorted(self.sessions):
            try:
                with self.owner() as owner:
                    owner.rpc("session.terminate", {"id": session}, timeout=5)
            except (smoke.SmokeError, *smoke.LOCAL_ERRORS):
                pass  # Owned-child cleanup is authoritative if RPC failed.
        try:
            self._stop()
        except (smoke.SmokeError, *smoke.LOCAL_ERRORS):
            return False
        return True


def _shim(path, shell):
    path.write_text("#!/bin/sh\n" + shell, encoding="utf-8")
    path.chmod(0o700)


def _deadline(_sig, _frame):
    raise FixtureDeadline


@contextmanager
def live_fixture(args, *, limit=540):
    check(getattr(args, "allow_live_provider", False), "real provider requires explicit --allow-live-provider")
    check(sys.platform == "linux" and smoke.CHILDREN.is_file(), "Linux with procfs child tracking is required")
    # Dedicated single-threaded executable, not for embedding in applications
    # that own other children/timers.
    check(not smoke.CHILDREN.read_text().strip(), "live fixture must start without unrelated children")
    libc = ctypes.CDLL(None, use_errno=True)
    check(libc.prctl(smoke.PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) == 0, "could not enable Linux child subreaper")
    old_term = signal.signal(signal.SIGTERM, smoke.interrupted)
    old_alarm = signal.signal(signal.SIGALRM, _deadline)
    old_umask = os.umask(0o077)
    try:
        with tempfile.TemporaryDirectory(prefix="acp-live-", dir="/tmp") as scratch:
            fx = None
            failed = False
            try:
                signal.setitimer(signal.ITIMER_REAL, limit)
                fx = Fixture(Path(scratch).resolve(), args)
                yield fx
            except FixtureDeadline:
                failed = True
                raise Blocked("overall live run limit reached; remaining acceptance unverified") from None
            except BaseException:
                failed = True
                raise
            finally:
                signal.setitimer(signal.ITIMER_REAL, 0)
                try:
                    clean = fx is None or fx.close()
                finally:
                    try:
                        daemon_forced = _terminate(fx.daemon if fx is not None else None)
                    finally:
                        forced = smoke.reap()
                if not clean or forced or daemon_forced:
                    note = "clean RPC shutdown and process cleanup not both confirmed"
                    if failed:
                        print(f"WARN cleanup: {note}", file=sys.stderr)
                    else:
                        raise smoke.SmokeError(note)
    finally:
        os.umask(old_umask)
        signal.signal(signal.SIGALRM, old_alarm)
        signal.signal(signal.SIGTERM, old_term)
