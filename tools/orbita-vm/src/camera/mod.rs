//! Explicit virtual camera. File paths remain host-side. Only validated
//! compressed images cross a local channel, one per complete guest request.
mod source;

use orbita_mobile::camera::{REQUEST_SIZE, Request};
use source::Source;
use std::{
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Choice {
    Demo,
    File(PathBuf),
}

impl Choice {
    pub(super) fn extract(args: &[String]) -> Result<(Option<Self>, Vec<String>), String> {
        let mut choice = None;
        let mut rest = Vec::new();
        for arg in args {
            let option = if arg == "--camera" {
                Self::Demo
            } else if let Some(path) = arg.strip_prefix("--camera=") {
                if path.is_empty() {
                    return Err("camera requires a non-empty input path".into());
                }
                Self::File(path.into())
            } else {
                rest.push(arg.clone());
                continue;
            };
            if choice.replace(option).is_some() {
                return Err("duplicate camera option".into());
            }
        }
        Ok((choice, rest))
    }

    pub(super) fn attach(
        self,
        cmd: &mut Command,
        session: &Path,
        bus: bool,
    ) -> Result<Endpoint, String> {
        let input = match &self {
            Choice::Demo => None,
            Choice::File(path) => Some(path.as_path()),
        };
        let source = Source::load(input)?;
        if !bus {
            cmd.args(["-device", "virtio-serial-pci,id=handset,max_ports=4"]);
        }
        let link = Link::prepare(cmd, session).map_err(|e| format!("camera channel: {e}"))?;
        cmd.args([
            "-device",
            "virtserialport,bus=handset.0,nr=3,name=org.orbita.camera.v1,chardev=cam",
        ]);
        Ok(Endpoint { source, link })
    }
}

fn serve(mut port: impl Read + Write, mut source: Source) -> io::Result<()> {
    loop {
        let mut bytes = [0u8; REQUEST_SIZE];
        if let Err(e) = port.read_exact(&mut bytes) {
            if e.kind() == io::ErrorKind::UnexpectedEof {
                return Ok(());
            }
            return Err(e);
        }
        let request = Request::parse(bytes).ok_or(io::ErrorKind::InvalidData)?;
        let jpeg = source.frame();
        port.write_all(
            &request
                .header(jpeg.len())
                .ok_or(io::ErrorKind::InvalidData)?,
        )?;
        port.write_all(jpeg)?;
        port.flush()?;
    }
}

pub(super) struct Endpoint {
    source: Source,
    link: Link,
}

pub(super) struct Worker(thread::JoinHandle<io::Result<()>>);

impl Endpoint {
    pub(super) fn start(self) -> Result<Worker, String> {
        let channel = self
            .link
            .connect()
            .map_err(|e| format!("camera handshake: {e}"))?;
        println!("camera=virtio-serial format=mjpeg mode=request");
        thread::Builder::new()
            .name("orbita-camera".into())
            .spawn(move || serve(channel, self.source))
            .map(Worker)
            .map_err(|e| format!("camera worker: {e}"))
    }
}

impl Worker {
    /// Called after QEMU closes the port, including a smoke-test shutdown.
    pub(super) fn finish(self) -> Result<(), String> {
        match self.0.join().map_err(|_| "camera worker panicked")? {
            Ok(()) => Ok(()),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::BrokenPipe
                        | io::ErrorKind::ConnectionReset
                        | io::ErrorKind::ConnectionAborted
                ) =>
            {
                Ok(())
            }
            Err(e) => Err(format!("camera transfer: {e}")),
        }
    }
}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

#[cfg(unix)]
struct Link(std::os::unix::net::UnixListener);

#[cfg(unix)]
impl Link {
    fn prepare(cmd: &mut Command, session: &Path) -> io::Result<Self> {
        // The reference runner owns a newly created 0700 session directory
        // and sets it as the child's cwd. Keep long paths out of QEMU options.
        let port = std::os::unix::net::UnixListener::bind(session.join("camera.sock"))?;
        port.set_nonblocking(true)?;
        cmd.args(["-chardev", "socket,id=cam,path=camera.sock,server=off"]);
        Ok(Self(port))
    }
    fn connect(self) -> io::Result<std::os::unix::net::UnixStream> {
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
struct Link(String);

#[cfg(windows)]
impl Link {
    fn prepare(cmd: &mut Command, session: &Path) -> io::Result<Self> {
        // QEMU's Windows pipe backend creates one duplex named pipe.
        // Use the private session's unique generated name, never a user path.
        let name = session
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(io::ErrorKind::InvalidInput)?;
        let name = format!("{name}-camera");
        cmd.arg("-chardev").arg(format!("pipe,id=cam,path={name}"));
        Ok(Self(format!(r"\\.\pipe\{name}")))
    }
    fn connect(self) -> io::Result<std::fs::File> {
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
struct Link;

#[cfg(not(any(unix, windows)))]
impl Link {
    fn prepare(_: &mut Command, _: &Path) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn connect(self) -> io::Result<std::fs::File> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opt_in_is_explicit_and_preserves_unrelated_switches() {
        let (choice, other) = Choice::extract(&[
            "--phone".into(),
            "--camera=My files/кадр.mjpg".into(),
            "--sim=4g".into(),
        ])
        .unwrap();
        assert_eq!(choice, Some(Choice::File("My files/кадр.mjpg".into())));
        assert_eq!(other, ["--phone", "--sim=4g"]);
        assert_eq!(Choice::extract(&[]).unwrap().0, None);
        assert_eq!(
            Choice::extract(&["--camera".into()]).unwrap().0,
            Some(Choice::Demo)
        );
        assert!(Choice::extract(&["--camera=".into()]).is_err());
        assert!(Choice::extract(&["--camera".into(), "--camera=a".into()]).is_err());
    }

    #[test]
    fn malformed_requests_cannot_select_a_path_or_trigger_data() {
        struct Trap(io::Cursor<Vec<u8>>);
        impl Read for Trap {
            fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
                self.0.read(bytes)
            }
        }
        impl Write for Trap {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                panic!("unexpected output")
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        for input in [b"../a.jpg", b"OCR1\0\0\0\0", b"CAM1\x01\0\0\0"] {
            let port = Trap(io::Cursor::new(input.to_vec()));
            assert!(serve(port, Source::load(None).unwrap()).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn private_socket_round_trip_uses_exactly_one_virtio_port() {
        use orbita_mobile::camera::{Capture, Receiver};
        use std::os::unix::{fs::DirBuilderExt, net::UnixStream};
        let base = std::env::temp_dir().join(format!("orbita-camera-{}", std::process::id()));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&base)
            .unwrap();
        for modem in [false, true] {
            let mut cmd = Command::new("qemu");
            let endpoint = Choice::Demo.attach(&mut cmd, &base, modem).unwrap();
            let args = cmd
                .get_args()
                .map(|v| v.to_str().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(
                args.iter()
                    .filter(|v| v.starts_with("virtio-serial-pci"))
                    .count(),
                usize::from(!modem)
            );
            assert!(args.contains(
                &"virtserialport,bus=handset.0,nr=3,name=org.orbita.camera.v1,chardev=cam"
            ));
            let mut port = UnixStream::connect(base.join("camera.sock")).unwrap();
            port.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let worker = endpoint.start().unwrap();
            let mut receiver = Receiver::default();
            let mut source = Source::load(None).unwrap();
            for _ in 0..3 {
                assert_eq!(
                    receiver.poll(22, 0, |data| port.write_all(data).is_ok()),
                    Capture::Pending
                );
                let expected = source.frame();
                let mut bytes = vec![0; expected.len() + orbita_mobile::camera::HEADER_SIZE];
                port.read_exact(&mut bytes).unwrap();
                for piece in bytes.chunks(23) {
                    receiver.input(piece);
                }
                assert_eq!(
                    receiver.poll(22, 1, |_| panic!()),
                    Capture::Jpeg(expected.to_vec())
                );
            }
            drop(port);
            worker.finish().unwrap();
            std::fs::remove_file(base.join("camera.sock")).unwrap();
        }
        std::fs::remove_dir(base).unwrap();
    }
}
