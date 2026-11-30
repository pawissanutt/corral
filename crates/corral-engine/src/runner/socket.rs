use std::{io, os::unix::net::UnixStream, path::Path, time::Instant};

use anyhow::{Context, Result, ensure};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    io::Errno,
    net::{self, AddressFamily, SocketAddrUnix, SocketType},
};

// A blocking Unix connect can wait indefinitely if the peer's listen backlog
// is full. Use the caller's same deadline for the dial and framed exchanges.
pub(super) fn connect(socket: &Path, deadline: Instant) -> Result<UnixStream> {
    ensure!(
        Instant::now() < deadline,
        "session host socket connection deadline elapsed"
    );
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let fd = net::socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        net::SocketFlags::CLOEXEC | net::SocketFlags::NONBLOCK,
        None,
    )?;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let fd = {
        let fd = net::socket(AddressFamily::UNIX, SocketType::STREAM, None)?;
        rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::CLOEXEC)?;
        fd
    };
    let stream = UnixStream::from(fd);
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    stream.set_nonblocking(true)?;
    let addr = SocketAddrUnix::new(socket)?;
    match net::connect(&stream, &addr) {
        Ok(()) => {}
        Err(Errno::INPROGRESS) => {
            let mut fds = [PollFd::new(&stream, PollFlags::OUT)];
            let remaining = deadline.saturating_duration_since(Instant::now());
            let timeout = Timespec {
                tv_sec: remaining
                    .as_secs()
                    .try_into()
                    .context("session host connect timeout overflow")?,
                tv_nsec: remaining.subsec_nanos().into(),
            };
            ensure!(
                poll(&mut fds, Some(&timeout))? > 0,
                "session host socket connection deadline elapsed"
            );
            if let Some(error) = stream.take_error()? {
                return Err(error.into());
            }
        }
        Err(error) => return Err(io::Error::from(error).into()),
    }
    stream.set_nonblocking(false)?;
    Ok(stream)
}
