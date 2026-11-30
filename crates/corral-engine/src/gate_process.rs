//! Own each gate command in a Linux subreaper, not a process group: gate descendants
//! can change groups and sessions. Only the subreaper keeps the work leases, until
//! Linux says it has no more children. This is cleanup, not a sandbox for hostile gates.
use std::{fs::File, process::Command};

use anyhow::Result;

pub(super) use linux::GateProcess;

/// Take ownership of the command: the one-shot exec hook borrows raw descriptors.
pub(super) fn spawn(command: Command, log: &File, tree_state: &File) -> Result<GateProcess> {
    linux::spawn(command, log, tree_state)
}

mod linux {
    use super::*;
    use std::{
        fs::OpenOptions,
        io::{self, Read as _},
        mem,
        os::{
            fd::{AsRawFd as _, FromRawFd as _, OwnedFd, RawFd},
            unix::process::{CommandExt as _, ExitStatusExt as _},
        },
        process::{Child, ExitStatus, Stdio},
        ptr,
    };

    use anyhow::Context as _;

    pub(crate) struct GateProcess {
        control: Option<OwnedFd>,
        report: File,
        child: Child,
        status: Option<ExitStatus>,
    }

    impl GateProcess {
        pub(crate) fn request_stop(&mut self) {
            // Dropping the runner (including process death) sends the same EOF.
            self.control.take();
        }

        pub(crate) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
            if self.status.is_some() {
                return Ok(self.status);
            }
            let Some(supervisor) = self.child.try_wait()? else {
                return Ok(None);
            };
            // A supervisor exit on its own is not proof of cleanup (e.g. SIGKILL).
            // The report pipe is nonblocking: unrelated concurrent forks cannot delay
            // a missing-report error by briefly inheriting its CLOEXEC writer.
            let mut raw = [0; mem::size_of::<libc::c_int>()];
            if !supervisor.success() || self.report.read_exact(&mut raw).is_err() {
                return Err(io::Error::other(format!(
                    "gate supervisor exited without confirming process-tree cleanup ({supervisor})"
                )));
            }
            let status = ExitStatus::from_raw(libc::c_int::from_ne_bytes(raw));
            self.status = Some(status);
            Ok(Some(status))
        }
    }

    /// Use this as the final command setup: the supervisor takes over the original
    /// fork child, and its child proceeds with the normal exec/error handshake.
    pub(super) fn spawn(
        mut command: Command,
        log: &File,
        tree_state: &File,
    ) -> Result<GateProcess> {
        // The children list is numbered by the procfs mount's PID namespace.
        // With an inherited ancestor mount, waitid cannot find our real children.
        let status =
            std::fs::read_to_string("/proc/self/status").context("read gate procfs identity")?;
        anyhow::ensure!(
            status
                .lines()
                .find_map(|line| line.strip_prefix("NSpid:"))
                .is_some_and(|ids| {
                    let mut ids = ids.split_whitespace();
                    ids.next().and_then(|id| id.parse().ok()) == Some(std::process::id())
                        && ids.next().is_none()
                }),
            "gate supervision requires /proc mounted in the runner's PID namespace"
        );
        let work =
            rustix::io::fcntl_dupfd_cloexec(log, 3).context("duplicate gate output lease")?;
        anyhow::ensure!(
            !rustix::fs::fcntl_getfl(tree_state)?.contains(rustix::fs::OFlags::APPEND),
            "gate tree state must support in-place updates"
        );
        let state = rustix::io::fcntl_dupfd_cloexec(tree_state, 3)
            .context("duplicate gate tree state file")?;
        let leases = corral_git::InheritedCommandLeases::duplicate_registered()?;
        let (control_read, control_write) = private_pipe().context("create gate control pipe")?;
        let (report_read, report_write) = private_pipe().context("create gate status pipe")?;

        // Opening, not dup'ing, gives the shell an independent open description,
        // so it can write the log but never holds the flock protecting it.
        let output = OpenOptions::new()
            .append(true)
            .open(format!("/proc/self/fd/{}", log.as_raw_fd()))
            .context("open unlocked gate output")?;
        command
            .stderr(Stdio::from(
                output.try_clone().context("clone gate stderr")?,
            ))
            .stdout(Stdio::from(output));

        let control = control_read.as_raw_fd();
        let report = report_write.as_raw_fd();
        let state_fd = state.as_raw_fd();
        let parent_ends = [control_write.as_raw_fd(), report_read.as_raw_fd()];
        let mut keep: Vec<_> = leases
            .fds()
            .chain([work.as_raw_fd(), control, report, state_fd])
            .collect();
        keep.sort_unstable();
        // SAFETY: the descriptor owners live across spawn. The hook only uses stack
        // operations and async-signal-safe functions or direct Linux syscalls; no
        // destructors run in the original fork child once the shell is forked.
        let child = unsafe {
            command.pre_exec(move || launch(&keep, parent_ends, control, report, state_fd));
            command.spawn()
        }
        .context("spawn supervised gate command (requires Linux close_range and proc children)")?;
        Ok(GateProcess {
            control: Some(control_write),
            report: report_read.into(),
            child,
            status: None,
        })
    }

    fn private_pipe() -> io::Result<(OwnedFd, OwnedFd)> {
        let [read, write] = pipe(libc::O_CLOEXEC | libc::O_NONBLOCK)?;
        // SAFETY: pipe2 returned two fresh descriptors, now owned here.
        let (read, write) = unsafe { (OwnedFd::from_raw_fd(read), OwnedFd::from_raw_fd(write)) };
        fn above_stdio(fd: OwnedFd) -> io::Result<OwnedFd> {
            if fd.as_raw_fd() < 3 {
                Ok(rustix::io::fcntl_dupfd_cloexec(&fd, 3)?)
            } else {
                Ok(fd)
            }
        }
        Ok((above_stdio(read)?, above_stdio(write)?))
    }

    fn pipe(flags: libc::c_int) -> io::Result<[RawFd; 2]> {
        let mut pair = [-1; 2];
        if unsafe { libc::pipe2(pair.as_mut_ptr(), flags) } == -1 {
            return Err(io::Error::last_os_error());
        }
        Ok(pair)
    }

    // Runs after std's chdir and stdio setup. Errors before the second fork use
    // std's exec error channel; the shell successor retains that same channel.
    fn launch(
        keep: &[RawFd],
        parent_ends: [RawFd; 2],
        control: RawFd,
        report: RawFd,
        state: RawFd,
    ) -> io::Result<()> {
        unsafe {
            let mut all: libc::sigset_t = mem::zeroed();
            let mut old_mask: libc::sigset_t = mem::zeroed();
            if libc::sigfillset(&mut all) == -1
                || libc::sigprocmask(libc::SIG_SETMASK, &all, &mut old_mask) == -1
                || libc::setsid() == -1
                || libc::prctl(
                    libc::PR_SET_CHILD_SUBREAPER,
                    1 as libc::c_ulong,
                    0 as libc::c_ulong,
                    0 as libc::c_ulong,
                    0 as libc::c_ulong,
                ) == -1
                || !close_range(u32::MAX, u32::MAX)
            {
                return Err(io::Error::last_os_error());
            }
            // A runner might inherit SIG_IGN/SA_NOCLDWAIT; zombies must stay
            // waitable until we reap them. The shell gets the original policy.
            let mut action: libc::sigaction = mem::zeroed();
            let mut old_chld: libc::sigaction = mem::zeroed();
            action.sa_sigaction = libc::SIG_DFL;
            if libc::sigemptyset(&mut action.sa_mask) == -1
                || libc::sigaction(libc::SIGCHLD, &action, &mut old_chld) == -1
            {
                return Err(io::Error::last_os_error());
            }
            let proc = libc::open(
                c"/proc/thread-self/children".as_ptr(),
                libc::O_RDONLY | libc::O_CLOEXEC,
            );
            let mut byte = 0u8;
            if proc == -1
                || libc::read(proc, (&raw mut byte).cast(), 1) == -1
                || libc::lseek(proc, 0, libc::SEEK_SET) == -1
            {
                return Err(io::Error::last_os_error());
            }
            // Probe both wait operations before letting user code run. In this
            // fresh process there are no children, so both must return ECHILD.
            if verify_waitable(libc::getpid()) || errno() != libc::ECHILD || !no_children() {
                return Err(io::Error::last_os_error());
            }
            let [ready_read, ready_write] = pipe(libc::O_CLOEXEC)?;
            let shell = fork_shell();
            if shell == -1 {
                return Err(io::Error::last_os_error());
            }
            if shell == 0 {
                for &fd in keep.iter().chain(&parent_ends) {
                    libc::close(fd);
                }
                libc::close(proc);
                libc::close(ready_write);
                let n = read_retry(ready_read, (&raw mut byte).cast(), 1);
                libc::close(ready_read);
                if n != 1 || byte != b'Y' {
                    return Err(io::Error::from_raw_os_error(libc::EIO));
                }
                // Keep a shell's group-signals away from the supervisor too.
                if libc::setsid() == -1
                    || libc::sigaction(libc::SIGCHLD, &old_chld, ptr::null_mut()) == -1
                    || libc::sigprocmask(libc::SIG_SETMASK, &old_mask, ptr::null_mut()) == -1
                {
                    return Err(io::Error::last_os_error());
                }
                return Ok(());
            }

            // This also closes std's private exec-error writer and the control
            // writer in the supervisor. The shell waits here until that succeeds.
            let active = close_except(keep, proc, ready_write) && mark_tree(state, b'A');
            if active {
                write_retry(ready_write, b"Y");
            }
            libc::close(ready_write);
            supervise(shell, control, report, proc, active.then_some(state));
        }
    }

    // The raw fork-equivalent clone avoids a second run of pthread_atfork hooks.
    // The result has its own address space and inherited stack, as with fork().
    unsafe fn fork_shell() -> libc::pid_t {
        #[cfg(target_arch = "s390x")]
        let (first, second) = (0 as libc::c_ulong, libc::SIGCHLD as libc::c_ulong);
        #[cfg(not(target_arch = "s390x"))]
        let (first, second) = (libc::SIGCHLD as libc::c_ulong, 0 as libc::c_ulong);
        unsafe {
            libc::syscall(libc::SYS_clone, first, second, 0usize, 0usize, 0usize) as libc::pid_t
        }
    }

    fn close_range(first: u32, last: u32) -> bool {
        unsafe { libc::syscall(libc::SYS_close_range, first, last, 0u32) == 0 }
    }

    fn close_except(keep: &[RawFd], a: RawFd, b: RawFd) -> bool {
        let extras = [a.min(b), a.max(b)];
        let mut static_fds = keep.iter().copied().peekable();
        let mut first = 0u32;
        for extra in extras {
            while let Some(fd) = static_fds.next_if(|fd| *fd < extra) {
                if !close_before(&mut first, fd as u32) {
                    return false;
                }
            }
            if !close_before(&mut first, extra as u32) {
                return false;
            }
        }
        for fd in static_fds {
            if !close_before(&mut first, fd as u32) {
                return false;
            }
        }
        close_range(first, u32::MAX)
    }

    fn close_before(first: &mut u32, keep: u32) -> bool {
        if *first < keep && !close_range(*first, keep - 1) {
            return false;
        }
        *first = keep + 1;
        true
    }

    const WAIT_FLAGS: libc::c_int = libc::WNOHANG | libc::__WALL;
    const POLL_MS: libc::c_int = 50;

    fn errno() -> libc::c_int {
        // Linux libc's errno is thread-local; no allocation or locking is needed.
        unsafe { *libc::__errno_location() }
    }

    fn read_retry(fd: RawFd, bytes: *mut libc::c_void, size: usize) -> libc::ssize_t {
        loop {
            let n = unsafe { libc::read(fd, bytes, size) };
            if n != -1 || errno() != libc::EINTR {
                return n;
            }
        }
    }

    fn write_retry(fd: RawFd, bytes: &[u8]) {
        // All writes are smaller than PIPE_BUF and either complete or fail.
        loop {
            if unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) } != -1
                || errno() != libc::EINTR
            {
                return;
            }
        }
    }

    // A marks that gate work can begin. D is written only once the tree is
    // drained. If the supervisor itself is killed, an unreplaced A lets a
    // restarting runner fail closed instead of relying on the released flock.
    fn mark_tree(fd: RawFd, byte: u8) -> bool {
        loop {
            let n = unsafe { libc::pwrite(fd, (&raw const byte).cast(), 1, 0) };
            if n != -1 || errno() != libc::EINTR {
                return n == 1;
            }
        }
    }

    fn verify_waitable(pid: libc::pid_t) -> bool {
        let mut info = mem::MaybeUninit::<libc::siginfo_t>::uninit();
        unsafe {
            libc::syscall(
                libc::SYS_waitid,
                libc::P_PID,
                pid,
                info.as_mut_ptr(),
                WAIT_FLAGS | libc::WEXITED | libc::WNOWAIT,
                ptr::null_mut::<libc::rusage>(),
            ) == 0
        }
    }

    fn no_children() -> bool {
        let mut status = 0;
        (unsafe { libc::waitpid(-1, &mut status, WAIT_FLAGS) }) == -1 && errno() == libc::ECHILD
    }

    fn supervise(
        shell: libc::pid_t,
        control: RawFd,
        report: RawFd,
        proc: RawFd,
        active: Option<RawFd>,
    ) -> ! {
        // If launch setup failed, the shell returns an exec error on READY EOF;
        // don't race that report by preemptively killing the never-started shell.
        let mut stopping = false;
        let mut shell_status = None;
        loop {
            // Bound a reap pass so that a stream of exiting children cannot
            // starve our checks for cancellation.
            for _ in 0..256 {
                let mut status = 0;
                let pid = unsafe { libc::waitpid(-1, &mut status, WAIT_FLAGS) };
                if pid > 0 {
                    if pid == shell
                        && shell_status.is_none()
                        && (libc::WIFEXITED(status) || libc::WIFSIGNALED(status))
                    {
                        shell_status = Some(status);
                        stopping = true;
                    }
                } else {
                    if pid == -1 && errno() == libc::ECHILD {
                        if let Some(fd) = active {
                            // Do not release leases if confirmation cannot be published,
                            // including if the controlling runner has already exited.
                            while !mark_tree(fd, b'D') {
                                unsafe { libc::poll(ptr::null_mut(), 0, 1000) };
                            }
                        }
                        if let Some(status) = shell_status {
                            write_retry(report, &status.to_ne_bytes());
                            unsafe { libc::_exit(0) };
                        }
                        unsafe { libc::_exit(125) };
                    }
                    break;
                }
            }
            if stopping {
                kill_children(proc);
                unsafe { libc::poll(ptr::null_mut(), 0, POLL_MS) };
            } else {
                let mut pfd = libc::pollfd {
                    fd: control,
                    events: libc::POLLIN,
                    revents: 0,
                };
                let n = unsafe { libc::poll(&mut pfd, 1, POLL_MS) };
                // No control bytes are expected. EOF, an unexpected byte or a
                // broken channel all request cleanup; none lets us exit early.
                stopping = n > 0 || (n < 0 && errno() != libc::EINTR);
            }
        }
    }

    fn kill_children(proc: RawFd) {
        if unsafe { libc::lseek(proc, 0, libc::SEEK_SET) } == -1 {
            return;
        }
        let mut buf = [0u8; 4096];
        let mut pid: libc::pid_t = 0;
        let mut valid = true;
        // proc may miss entries while children exit, or a killed child may have
        // descendants newly reparented to us. Sweep again until waitpid ECHILD.
        for _ in 0..256 {
            let n = read_retry(proc, buf.as_mut_ptr().cast(), buf.len());
            if n < 0 {
                return;
            }
            let Some(bytes) = buf.get(..n as usize) else {
                return;
            };
            for &byte in bytes {
                if byte.is_ascii_whitespace() {
                    if valid {
                        kill_owned_child(pid);
                    }
                    pid = 0;
                    valid = true;
                } else if byte.is_ascii_digit() && valid {
                    if let Some(next) = pid
                        .checked_mul(10)
                        .and_then(|v| v.checked_add((byte - b'0').into()))
                    {
                        pid = next;
                    } else {
                        valid = false;
                    }
                } else {
                    valid = false;
                }
            }
            if n == 0 {
                if valid {
                    kill_owned_child(pid);
                }
                return;
            }
        }
    }

    fn kill_owned_child(pid: libc::pid_t) {
        // /proc is only a candidate list. WNOWAIT checks that this is still our
        // child (including a live one with no status via WNOHANG). This is the
        // sole waiting thread and zombies aren't auto-reaped, so the validated
        // PID cannot be reused between waitid and kill.
        if pid > 0 && verify_waitable(pid) {
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_the_shells_exec_error_to_spawn() {
        let temp = tempfile::tempdir().unwrap();
        let log = File::create(temp.path().join("log")).unwrap();
        log.lock().unwrap();
        let state = temp.path().join("tree.state");
        let error = spawn(
            Command::new(temp.path().join("missing-command")),
            &log,
            &File::create(&state).unwrap(),
        )
        .err()
        .expect("spawn swallowed the shell's exec failure");
        assert_eq!(
            error.downcast_ref::<std::io::Error>().unwrap().kind(),
            std::io::ErrorKind::NotFound
        );
        assert_eq!(std::fs::read(state).unwrap(), b"D");
    }
}
