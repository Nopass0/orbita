//! Drive the same no_std guest engine on both ends of the actual Unix
//! broker. No QEMU, guest images, external networks, or user files needed.
#![cfg(unix)]

use orbita_mobile::nearby::{Link, Mode, State};
use std::{
    fs,
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

struct Broker {
    root: PathBuf,
    process: Child,
}

impl Broker {
    fn start() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("orbita-links-{}-{nonce}", std::process::id()));
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/orbita_nearby.py");
        let process = Command::new("python3")
            .args(["-B", "-E", "-s"])
            .arg(script)
            .arg("serve")
            .arg(&root)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut broker = Broker { root, process };
        let mut status = String::new();
        BufReader::new(broker.process.stdout.take().unwrap())
            .read_line(&mut status)
            .unwrap();
        assert!(status.contains("\"usb\": true"), "{status}");
        broker
    }
    fn request(&self, value: &str) -> String {
        let mut stream = UnixStream::connect(self.root.join("control.sock")).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        writeln!(stream, "{value}").unwrap();
        let mut response = String::new();
        BufReader::new(stream).read_line(&mut response).unwrap();
        assert!(!response.contains("error"), "{response}");
        response
    }
}

impl Drop for Broker {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct Endpoint {
    port: UnixStream,
    link: Link,
    name: &'static str,
}

impl Endpoint {
    fn open(broker: &Broker, name: &'static str) -> Self {
        let port = UnixStream::connect(broker.root.join(format!("{name}.sock"))).unwrap();
        port.set_read_timeout(Some(Duration::from_millis(3)))
            .unwrap();
        port.set_write_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut link = Link::default();
        link.transport_changed(true);
        link.configure(Some(Mode::Usb), name).unwrap();
        Self { port, link, name }
    }
    fn step(&mut self, ms: u64) {
        let mut buf = [0u8; 613];
        for _ in 0..64 {
            match self.port.read(&mut buf) {
                Ok(0) => {
                    self.link.transport_changed(false);
                    break;
                }
                Ok(n) => self.link.input(&buf[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => break,
                Err(e) => panic!("{} link failed: {e}", self.name),
            }
        }
        self.link.poll(ms, |bytes| {
            self.port.write_all(bytes).unwrap();
            true
        });
    }
}

struct Pair {
    a: Endpoint,
    b: Endpoint,
    broker: Broker,
    start: Instant,
}
impl Pair {
    fn open() -> Self {
        let broker = Broker::start();
        let a = Endpoint::open(&broker, "a");
        let b = Endpoint::open(&broker, "b");
        Self {
            a,
            b,
            broker,
            start: Instant::now(),
        }
    }
    fn until(&mut self, accept: impl Fn(&Link, &Link) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(12);
        while !accept(&self.a.link, &self.b.link) {
            let ms = self.start.elapsed().as_millis() as u64;
            self.a.step(ms);
            self.b.step(ms);
            assert!(
                Instant::now() < deadline,
                "states {:?}, {:?}",
                self.a.link.status(),
                self.b.link.status()
            );
        }
    }
}

#[test]
fn physical_socket_pair_preserves_both_directions_with_mode_switch_and_approval() {
    let mut pair = Pair::open();
    pair.until(|a, b| {
        a.status().peer.as_deref() == Some("b") && b.status().peer.as_deref() == Some("a")
    });
    assert_eq!(pair.a.link.station(), Some('A'));
    assert_eq!(pair.b.link.station(), Some('B'));
    let bytes = (0..95017).map(|i| (i % 239) as u8).collect::<Vec<_>>();
    pair.a.link.offer("notes.csv", bytes.clone()).unwrap();
    pair.until(|_, b| matches!(b.status().state, State::Incoming { .. }));
    assert!(pair.b.link.take_received().is_none());
    let before = pair.broker.request("stats");
    assert_eq!(before.matches("\"usb_bytes\": 0").count(), 2);
    assert!(!before.contains("notes"));
    pair.b.link.accept().unwrap();
    pair.until(|_, b| matches!(b.status().state, State::Received { .. }));
    assert_eq!(
        pair.b.link.take_received(),
        Some(("notes.csv".into(), bytes))
    );
    assert!(matches!(pair.a.link.status().state, State::Sending { .. }));
    pair.b.link.complete_receive(true);
    pair.until(|a, _| a.status().state == State::Sent);
    assert!(
        pair.broker
            .request("stats")
            .contains("\"usb_bytes\": 95017")
    );
    pair.a.link.acknowledge();
    pair.broker.request("usb off");
    pair.until(|a, b| !a.status().cable && !b.status().cable && a.status().peer.is_none());
    pair.a.link.configure(Some(Mode::Bluetooth), "one").unwrap();
    pair.b.link.configure(Some(Mode::Bluetooth), "two").unwrap();
    pair.until(|a, b| {
        a.status().peer.as_deref() == Some("two") && b.status().peer.as_deref() == Some("one")
    });
    pair.b.link.offer("ответ", vec![9; 14_007]).unwrap();
    pair.until(|a, _| matches!(a.status().state, State::Incoming { .. }));
    pair.broker.request("usb on");
    pair.a.link.accept().unwrap();
    pair.until(|a, _| matches!(a.status().state, State::Received { .. }));
    assert_eq!(
        pair.a.link.take_received(),
        Some(("ответ".into(), vec![9; 14_007]))
    );
    pair.a.link.complete_receive(true);
    pair.until(|_, b| b.status().state == State::Sent);
    let stats = pair.broker.request("stats");
    assert!(stats.contains("\"bluetooth_bytes\": 14007"));
    assert_eq!(stats.matches("\"saved\": 1").count(), 2);
    pair.b.link.acknowledge();
    pair.a.link.offer("cancel", vec![0; 56]).unwrap();
    pair.until(|_, b| matches!(b.status().state, State::Incoming { .. }));
    pair.broker.request("disconnect b");
    pair.until(|a, b| {
        a.status().state == State::Disconnected && b.status().state == State::Disconnected
    });
    assert!(pair.b.link.accept().is_err());
}
