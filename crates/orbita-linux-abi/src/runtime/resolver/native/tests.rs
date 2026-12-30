use super::*;
use crate::{
    runtime::{Machine, ip::Policy},
    store::Store,
};
use core::cell::{Cell, RefCell};
use orbita_net::{Ipv4Address, NetworkStack};

const LOOP: Ipv4Address = Ipv4Address::LOCALHOST;
const DEST: [u8; 16] = [2, 0, 0, 53, 127, 0, 0, 53, 0, 0, 0, 0, 0, 0, 0, 0];
const Q: &[u8] = b"\x12\x34\x01\x00\0\x01\0\0\0\0\0\0\x07Example\x03org\0\0\x01\0\x01";

std::thread_local! {
    static NET: RefCell<NetworkStack> = RefCell::new(NetworkStack::new());
    static ACTIVE: Cell<bool> = const { Cell::new(true) };
}

struct Owner;
impl Access for Owner {
    fn apply<T>(op: impl FnOnce(&mut NetworkStack) -> Result<T>) -> Result<T> {
        if !ACTIVE.get() {
            return Err(13);
        }
        NET.with_borrow_mut(op)
    }

    fn allow(_: &NetworkStack, _: SocketAddr) -> bool {
        panic!("DNS cannot open a client TCP connection")
    }
}

fn begin(m: &mut Machine<'_>) -> (u64, usize, u64) {
    ACTIVE.set(true);
    let server = NET.with_borrow_mut(|net| {
        *net = NetworkStack::new();
        net.udp_bind(LOOP, 5300).unwrap()
    });
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.write(p, &DEST).unwrap();
    m.vm.write(p + 64, Q).unwrap();
    m.ip = Policy::Client;
    m.resolver = Some(Service::new::<Owner>(Some((LOOP, 5300)).into()));
    let fd = m.network(41, [2, 0x80802, 17, 0, 0, 0]).unwrap();
    (p, server, fd)
}

fn serve(server: usize) {
    NET.with_borrow_mut(|net| {
        net.tcp_pump();
        let mut request = [0; 512];
        let (n, ip, port) = net.udp_recv(server, &mut request).unwrap();
        assert_eq!(ip, LOOP);
        assert_eq!(n, Q.len() + 11);
        assert_eq!(&request[12..Q.len()], &Q[12..]);
        let mut reply = request[..Q.len()].to_vec();
        reply[2..4].copy_from_slice(&[0x81, 0x80]);
        reply[7] = 1;
        reply[10..12].fill(0);
        reply.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 5, 0, 4, 192, 0, 2, 1]);
        assert!(net.udp_send_to(server, LOOP, port, &reply));
        net.tcp_pump();
    });
}

#[test]
fn libc_dns_connect_sendto_and_peek_use_the_owned_native_stack() {
    for connected in [false, true] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let (p, server, fd) = begin(&mut m);
        let socket = m.events.socket(fd as i32).unwrap();
        assert_eq!(socket.borrow_mut().ready(), OUT);
        if connected {
            assert_eq!(m.network(42, [fd, p, 16, 0, 0, 0]), Ok(0));
            m.vm.put(p + 128, 16).unwrap();
            assert_eq!(m.network(52, [fd, p + 192, p + 128, 0, 0, 0]), Ok(0));
            assert_eq!(m.vm.read(p + 192, 16).unwrap(), DEST);
        }
        let n = Q.len() as u64;
        let address = if connected { 0 } else { p };
        assert_eq!(m.network(44, [fd, p + 64, n, 0, address, 16]), Ok(n));
        assert_eq!(m.network(45, [fd, p + 256, 512, 0, 0, 0]), Err(11));
        serve(server);
        assert_eq!(socket.borrow_mut().ready(), IN | OUT);
        for flags in [2, 0] {
            m.vm.put(p + 128, 16).unwrap();
            assert_eq!(
                m.network(45, [fd, p + 256, 512, flags, p + 192, p + 128]),
                Ok(n + 16)
            );
            assert_eq!(m.vm.read(p + 192, 16).unwrap(), DEST);
            assert_eq!(m.vm.read(p + 256, 4).unwrap(), [0x12, 0x34, 0x81, 0x80]);
            assert_eq!(m.vm.read(p + 256 + n + 12, 4).unwrap(), [192, 0, 2, 1]);
        }
        assert_eq!(socket.borrow_mut().ready(), OUT);
    }
}

#[test]
fn no_ambient_dns_or_raw_datagrams_and_revoke_before_consuming_a_peek() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    for policy in [Policy::Offline, Policy::Client] {
        m.ip = policy;
        assert_eq!(m.network(41, [2, 2, 17, 0, 0, 0]), Err(97));
    }
    let (p, server, fd) = begin(&mut m);
    let n = Q.len() as u64;
    for args in [
        [2, 2, 6, 0, 0, 0],
        [10, 2, 17, 0, 0, 0],
        [2, 0x42, 17, 0, 0, 0],
    ] {
        assert_eq!(m.network(41, args), Err(97));
    }
    m.vm.write(p + 7, &[1]).unwrap();
    assert_eq!(m.network(42, [fd, p, 16, 0, 0, 0]), Err(13));
    assert_eq!(m.network(44, [fd, p + 64, n, 0, p, 16]), Err(13));
    assert_eq!(m.network(44, [fd, p + 64, n, 0, 0, 0]), Err(89));
    m.vm.write(p, &DEST).unwrap();
    assert_eq!(m.network(44, [fd, p + 64, n - 1, 0, p, 16]), Err(22));
    NET.with_borrow_mut(|net| {
        net.tcp_pump();
        assert!(net.udp_recv(server, &mut [0; 512]).is_none());
    });
    assert_eq!(m.network(44, [fd, p + 64, n, 0, p, 16]), Ok(n));
    serve(server);
    assert_eq!(m.network(45, [fd, p + 256, 4, 2, 0, 0]), Ok(4));
    ACTIVE.set(false);
    assert_eq!(m.network(45, [fd, p + 256, 512, 0, 0, 0]), Err(13));
    assert_eq!(m.network(41, [2, 2, 17, 0, 0, 0]), Err(13));
}
