//! A private application can publish a lock and a pathname socket through
//! symlinks, then remove both without touching another process family.
use crate::runtime::{Machine, ip::Policy};
use crate::store::Store;

fn socket(m: &mut Machine<'_>) -> u64 {
    m.network(41, [1, 0x80801, 0, 0, 0, 0]).unwrap()
}

fn watch(m: &mut Machine<'_>, at: u64, directory: &[u8]) -> u64 {
    let fd = m.event_syscall(294, [0x80800, 0, 0, 0, 0, 0]).unwrap();
    m.vm.write(at, directory).unwrap();
    assert_eq!(m.event_syscall(254, [fd, at, 0x300, 0, 0, 0]), Ok(1));
    fd
}

#[test]
fn lock_and_socket_symlinks_publish_one_private_listener() {
    const SERVER: &[u8] = b"\x01\0/tmp/session/SingletonSocket\0";
    const CLIENT: &[u8] = b"\x01\0/home/.config/browser/SingletonSocket\0";
    for (mask, expected) in [(0o077, 0o700), (0o022, 0o755), (0o177, 0o600)] {
        let mut fs = Store::new();
        fs.mkdir_all("/home/.config/browser");
        fs.mkdir_all("/tmp/session");
        let mut m = Machine::new(&mut fs, false);
        m.ip = Policy::Offline;
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let (client, lock, target, out) = (p + 128, p + 256, p + 384, p + 512);
        let dir = watch(&mut m, out, b"/tmp/session\0");
        m.files(95, [mask, 0, 0, 0, 0, 0]).unwrap();
        m.vm.write(p, SERVER).unwrap();
        m.vm.write(client, CLIENT).unwrap();
        m.vm.write(lock, b"/home/.config/browser/SingletonLock\0")
            .unwrap();
        m.vm.write(target, b"orbita-1\0").unwrap();
        assert_eq!(m.files(88, [target, lock, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(88, [target, lock, 0, 0, 0, 0]), Err(17));
        assert_eq!(m.files(89, [lock, out, 128, 0, 0, 0]), Ok(8));
        assert_eq!(m.vm.read(out, 8).unwrap(), b"orbita-1");
        assert_eq!(m.files(88, [p + 2, client + 2, 0, 0, 0, 0]), Ok(0));
        let server = socket(&mut m);
        let peer = socket(&mut m);
        let bind = [server, p, SERVER.len() as u64, 0, 0, 0];
        let connect = [peer, client, CLIENT.len() as u64, 0, 0, 0];
        assert_eq!(m.network(42, connect), Err(2));
        assert_eq!(m.network(49, bind), Ok(0));
        assert_eq!(m.network(50, [server, 1, 0, 0, 0, 0]), Ok(0));
        m.files(95, [0, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(
            m.network(49, [peer, p, SERVER.len() as u64, 0, 0, 0]),
            Err(98)
        );
        for path in [p + 2, client + 2] {
            assert_eq!(m.files(4, [path, out, 0, 0, 0, 0]), Ok(0));
            assert_eq!(m.vm.word(out + 24).unwrap() & 0o177777, 0o140000 | expected);
        }
        assert_eq!(m.network(42, connect), Ok(0));
        let accepted = m.network(288, [server, 0, 0, 0x80800, 0, 0]).unwrap();
        assert_eq!(m.files(87, [p + 2, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(4, [client + 2, out, 0, 0, 0, 0]), Err(2));
        // An unlinked listener cannot invalidate the accepted stream.
        assert_eq!(m.files(1, [peer, target, 8, 0, 0, 0]), Ok(8));
        assert_eq!(m.files(0, [accepted, out, 8, 0, 0, 0]), Ok(8));
        assert_eq!(m.vm.read(out, 8).unwrap(), b"orbita-1");
        assert_eq!(m.files(0, [dir, out, 512, 0, 0, 0]), Ok(64));
        for (offset, event) in [(0, 0x100), (32, 0x200)] {
            assert_eq!(m.vm.word(out + offset), Ok(1 | event << 32));
            assert_eq!(
                m.vm.read(out + offset + 16, 16).unwrap(),
                b"SingletonSocket\0"
            );
        }
        assert_eq!(m.files(87, [client + 2, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(87, [lock, 0, 0, 0, 0, 0]), Ok(0));
    }
}

#[test]
fn bind_requires_parent_write_and_ancestor_search_before_creating_a_name() {
    let mut fs = Store::new();
    fs.mkdir_all("/tmp/dir/run");
    fs.links.insert("/tmp/alias".into(), "/tmp/dir/run".into());
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let fd = socket(&mut m);
    let watch = watch(&mut m, p + 256, b"/tmp/dir/run\0");
    let name = b"\x01\0/tmp/alias/owner\0";
    let bind = [fd, p, name.len() as u64, 0, 0, 0];
    m.vm.write(p, name).unwrap();
    for (parent, mode) in [
        ("/tmp/dir", 0o600),
        ("/tmp/dir/run", 0o500),
        ("/tmp/dir/run", 0o600),
    ] {
        m.fs.modes.insert(parent.into(), mode);
        assert_eq!(m.network(49, bind), Err(13));
        assert!(!m.domain.contains("/tmp/dir/run/owner"));
        assert!(!m.fs.modes.contains_key("/tmp/dir/run/owner"));
        assert_eq!(m.files(0, [watch, p + 256, 64, 0, 0, 0]), Err(11));
        m.fs.modes.insert(parent.into(), 0o700);
    }
    assert_eq!(m.network(49, bind), Ok(0));
    assert!(m.domain.contains("/tmp/dir/run/owner"));
    assert_eq!(m.files(0, [watch, p + 256, 64, 0, 0, 0]), Ok(32));
    assert_eq!(m.vm.read(p + 272, 6).unwrap(), b"owner\0");
}

#[test]
fn abstract_names_are_independent_of_filesystem_masks_and_events() {
    let mut fs = Store::new();
    let mut m = Machine::new(&mut fs, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let watch = watch(&mut m, p + 256, b"/tmp\0");
    let fd = socket(&mut m);
    let peer = socket(&mut m);
    m.files(95, [0o777, 0, 0, 0, 0, 0]).unwrap();
    let name = b"\x01\0\0/tmp/signal";
    m.vm.write(p, name).unwrap();
    assert_eq!(m.network(49, [fd, p, name.len() as u64, 0, 0, 0]), Ok(0));
    assert_eq!(m.network(50, [fd, 1, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.network(42, [peer, p, name.len() as u64, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(0, [watch, p + 256, 64, 0, 0, 0]), Err(11));
    assert!(!m.fs.modes.contains_key("/tmp/signal"));
}
