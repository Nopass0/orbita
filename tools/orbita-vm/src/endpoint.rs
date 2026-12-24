//! Private, single-client streams for the VM's named sensor and camera ports.
use std::{
    io,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub(super) enum Channel {
    Camera,
    Sensors,
}
impl Channel {
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Camera => ("camera", "cam"),
            Self::Sensors => ("sensors", "sensor"),
        }
    }
}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

#[cfg(unix)]
pub(super) struct Link(std::os::unix::net::UnixListener);

#[cfg(unix)]
impl Link {
    pub(super) fn prepare(cmd: &mut Command, session: &Path, channel: Channel) -> io::Result<Self> {
        let (label, id) = channel.names();
        // The reference runner owns a newly created 0700 session directory
        // and sets it as the child's cwd. Keep long paths out of QEMU options.
        let port = std::os::unix::net::UnixListener::bind(session.join(format!("{label}.sock")))?;
        port.set_nonblocking(true)?;
        cmd.arg("-chardev")
            .arg(format!("socket,id={id},path={label}.sock,server=off"));
        Ok(Self(port))
    }
    pub(super) fn connect(self) -> io::Result<std::os::unix::net::UnixStream> {
        let deadline = Instant::now() + CONNECT_TIMEOUT;
        loop {
            match self.0.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(false)?;
                    return Ok(stream);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                    thread::sleep(Duration::from_millis(20));
                }
                Err(e) => return Err(e),
            }
        }
    }
}

#[cfg(windows)]
pub(super) struct Link(String);

#[cfg(windows)]
impl Link {
    pub(super) fn prepare(cmd: &mut Command, session: &Path, channel: Channel) -> io::Result<Self> {
        let (label, id) = channel.names();
        // QEMU's Windows pipe backend creates one duplex named pipe.
        // Use the private session's unique generated name, never a user path.
        let name = session
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(io::ErrorKind::InvalidInput)?;
        let name = format!("{name}-{label}");
        cmd.arg("-chardev").arg(format!("pipe,id={id},path={name}"));
        Ok(Self(format!(r"\\.\pipe\{name}")))
    }
    pub(super) fn connect(self) -> io::Result<std::fs::File> {
        let deadline = Instant::now() + CONNECT_TIMEOUT;
        loop {
            match std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&self.0)
            {
                Ok(stream) => return Ok(stream),
                Err(e) if e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(231) => {
                    if Instant::now() >= deadline {
                        return Err(io::ErrorKind::TimedOut.into());
                    }
                    thread::sleep(Duration::from_millis(20));
                }
                Err(e) => return Err(e),
            }
        }
    }
}

#[cfg(not(any(unix, windows)))]
pub(super) struct Link;

#[cfg(not(any(unix, windows)))]
impl Link {
    pub(super) fn prepare(_: &mut Command, _: &Path, _: Channel) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub(super) fn connect(self) -> io::Result<std::fs::File> {
        Err(io::ErrorKind::Unsupported.into())
    }
}
