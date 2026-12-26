use base64ct::{Base64, Encoding};
use boringtun::{
    noise::{Tunn, TunnResult},
    x25519,
};
use orbita_fs::diskfs::{OrbitaDiskFs, SECTOR, SectorDevice};
use orbita_net::{
    Ipv4Address, Ipv4Header,
    icmp::{IcmpKind, IcmpMessage},
    ipv4::protocol,
};
use std::{
    env,
    fs::{File, OpenOptions},
    io::ErrorKind,
    net::UdpSocket,
    os::unix::fs::{FileExt, OpenOptionsExt},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const GUEST: Ipv4Address = Ipv4Address([10, 83, 0, 1]);
const PEER: Ipv4Address = Ipv4Address([10, 83, 0, 2]);

struct Disk(File);

impl SectorDevice for Disk {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        self.0
            .read_exact_at(out, u64::from(lba) * SECTOR as u64)
            .is_ok()
    }
    fn write_sector(&mut self, lba: u32, bytes: &[u8; SECTOR]) -> bool {
        self.0
            .write_all_at(bytes, u64::from(lba) * SECTOR as u64)
            .is_ok()
    }
}

fn key() -> Zeroizing<[u8; 32]> {
    let mut bytes = Zeroizing::new([0; 32]);
    getrandom::getrandom(&mut bytes[..]).expect("OS entropy");
    bytes
}

/// Write only to the fresh disposable disk provided by the runner.
/// The fixture key never appears in arguments, stdout or screenshots.
fn seed(port: u16) -> Tunn {
    const BLOCKS: u32 = 32 * 2048;
    let path = env::args_os().nth(1).expect("new test disk");
    let mut disk = Disk(
        OpenOptions::new()
            .create_new(true)
            .mode(0o600)
            .read(true)
            .write(true)
            .open(path)
            .expect("new private test disk"),
    );
    disk.0.set_len(u64::from(BLOCKS) * SECTOR as u64).unwrap();
    OrbitaDiskFs::format(&mut disk, BLOCKS).unwrap();
    let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
    let guest = key();
    let client_key = x25519::PublicKey::from(&x25519::StaticSecret::from(*guest));
    let server = x25519::StaticSecret::from(*key());
    let server_key = x25519::PublicKey::from(&server);
    let mut text = Zeroizing::new([0u8; 44]);
    let mut public = [0u8; 44];
    let data = Zeroizing::new(format!(
        "[Interface]\nAddress=10.83.0.1/32\nPrivateKey={}\n[Peer]\nPublicKey={}\nEndpoint=10.0.2.2:{port}\nAllowedIPs=10.83.0.2/32\nPersistentKeepalive=10\n",
        Base64::encode(&guest[..], &mut text[..]).unwrap(),
        Base64::encode(server_key.as_bytes(), &mut public).unwrap()
    ));
    assert!(fs.write_file(&mut disk, "/home/user/VPN/Local lab.conf", data.as_bytes()));
    disk.0.sync_all().unwrap();
    Tunn::new(server, client_key, None, None, 3, None)
}

fn echo(packet: &[u8], out: &mut [u8]) -> Option<usize> {
    let ip = Ipv4Header::parse(packet)?;
    if ip.source != GUEST || ip.destination != PEER || ip.protocol != protocol::ICMP {
        return None;
    }
    let req = IcmpMessage::parse(ip.payload(packet))?;
    if req.kind != IcmpKind::EchoRequest || req.payload != b"orbita-ping-0123456789abcdef" {
        return None;
    }
    let size = IcmpMessage::build_echo(
        IcmpKind::EchoReply,
        req.identifier,
        req.sequence,
        req.payload,
        &mut out[20..],
    )?;
    let n = Ipv4Header::build(PEER, GUEST, protocol::ICMP, size, 13, 64, &mut out[..20])?;
    Some(n + size)
}

pub(super) fn run() {
    let sock = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
    sock.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    let mut peer = seed(sock.local_addr().unwrap().port());
    println!("VPN_FIXTURE_READY");
    let deadline = Instant::now() + Duration::from_secs(420);
    let mut packet = [0; 2048];
    let mut plain = [0; 2048];
    let mut wire = [0; 2048];
    let mut response = [0; 2048];
    while Instant::now() < deadline {
        let (n, addr) = match sock.recv_from(&mut packet) {
            Ok(value) => value,
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => continue,
            Err(e) => panic!("local UDP fixture failed: {e}"),
        };
        if !addr.ip().is_loopback() {
            continue;
        }
        match peer.decapsulate(Some(addr.ip()), &packet[..n], &mut plain) {
            TunnResult::WriteToNetwork(out) => {
                sock.send_to(out, addr).unwrap();
                println!("VPN_HANDSHAKE_REPLY");
            }
            TunnResult::WriteToTunnelV4(data, _) => {
                let Some(size) = echo(data, &mut response) else {
                    continue;
                };
                if let TunnResult::WriteToNetwork(out) =
                    peer.encapsulate(&response[..size], &mut wire)
                {
                    sock.send_to(out, addr).unwrap();
                    println!("VPN_ECHO_VERIFIED");
                }
            }
            _ => (),
        }
    }
}
