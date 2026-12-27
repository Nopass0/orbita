//! Network policy for the lifetime of a single application tree.
//! Children and execve use the same machine and cannot widen this policy.
//! Programs can only reach the network through owner-provided operations.
use core::net::SocketAddr;
#[cfg(feature = "tools")]
use core::net::{Ipv4Addr, SocketAddrV4};

#[cfg(feature = "tools")]
const FIXTURE_ORIGIN: SocketAddr =
    SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::new(10, 0, 2, 2), 18166));

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Policy {
    #[cfg(feature = "tools")]
    Online,
    Offline,
    #[cfg(not(feature = "tools"))]
    Client,
    #[cfg(feature = "tools")]
    ChromiumFixture,
}

impl Policy {
    pub(super) fn socket(self, domain: u64, kind: u64, protocol: u64) -> bool {
        if domain == 1 {
            // Private AF_UNIX sockets and descriptor passing are scoped to
            // this machine. Their names never leave the guest.
            return true;
        }
        match self {
            #[cfg(feature = "tools")]
            Self::Online => true,
            Self::Offline => false,
            #[cfg(not(feature = "tools"))]
            Self::Client => {
                matches!(domain, 2 | 10) && kind & !0x80800 == 1 && matches!(protocol, 0 | 6)
            }
            #[cfg(feature = "tools")]
            Self::ChromiumFixture => {
                domain == 2 && kind & !0x80800 == 1 && matches!(protocol, 0 | 6)
            }
        }
    }

    pub(super) fn destination(self, address: SocketAddr) -> bool {
        match self {
            #[cfg(feature = "tools")]
            Self::Online => true,
            Self::Offline => false,
            #[cfg(not(feature = "tools"))]
            Self::Client => {
                address.port() != 0
                    && !address.ip().is_unspecified()
                    && !address.ip().is_multicast()
                    && address.ip() == address.ip().to_canonical()
            }
            #[cfg(feature = "tools")]
            Self::ChromiumFixture => address == FIXTURE_ORIGIN,
        }
    }
}

#[cfg(all(test, feature = "tools"))]
mod tests {
    use super::*;
    use crate::{runtime::Machine, store::Store};

    #[test]
    fn only_a_tcp_client_to_the_test_server_can_leave_the_private_namespace() {
        let policy = Policy::ChromiumFixture;
        for kind in [1, 0x801, 0x80001, 0x80801] {
            assert!(policy.socket(2, kind, 6));
            assert!(policy.socket(2, kind, 0));
            assert!(!policy.socket(10, kind, 6));
        }
        assert!(policy.destination(FIXTURE_ORIGIN));
        for other in [
            "10.0.2.2:53",
            "10.0.2.2:18165",
            "10.0.2.2:18167",
            "10.0.2.3:18166",
            "127.0.0.1:18166",
            "[::ffff:10.0.2.2]:18166",
            "192.0.2.1:443",
        ] {
            let other = other.parse().unwrap();
            assert!(!policy.destination(other));
            assert!(Policy::Online.destination(other));
            assert!(!Policy::Offline.destination(other));
        }
        for args in [
            (2, 2, 17),
            (2, 2, 0),
            (2, 3, 0),
            (2, 1, 17),
            (10, 2, 0),
            (17, 1, 0),
        ] {
            assert!(!policy.socket(args.0, args.1, args.2));
        }
    }

    #[test]
    fn fixture_blocks_dns_bind_listen_and_redirects_before_host_network_access() {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        m.ip = Policy::ChromiumFixture;
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        assert_eq!(m.network(41, [2, 2, 17, 0, 0, 0]), Err(97));
        assert_eq!(m.network(41, [10, 1, 6, 0, 0, 0]), Err(97));
        assert_eq!(m.network(53, [1, 1, 0, p, 0, 0]), Ok(0));
        let fd = m.network(41, [2, 0x801, 6, 0, 0, 0]).unwrap();
        // An external documentation address with the permitted port.
        let mut bytes = [0; 16];
        bytes[0] = 2;
        bytes[2..4].copy_from_slice(&18166_u16.to_be_bytes());
        bytes[4..8].copy_from_slice(&[192, 0, 2, 1]);
        m.vm.write(p, &bytes).unwrap();
        assert_eq!(m.network(42, [fd, p, 16, 0, 0, 0]), Err(13));
        assert_eq!(m.network(44, [fd, p, 1, 0, p, 16]), Err(13));
        for n in [43, 49, 50, 288] {
            assert_eq!(m.network(n, [fd, p, 16, 0, 0, 0]), Err(13));
        }
    }
}
