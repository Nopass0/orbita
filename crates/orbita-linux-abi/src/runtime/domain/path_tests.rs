//! Exercise the same pathname APIs a Wayland client uses before connect.
use crate::runtime::{Machine, environment, ip::Policy};
use crate::store::Store;

const ADDRESS: &[u8] = b"\x01\0/run/user/1000/wayland-0\0";
const LEN: u64 = ADDRESS.len() as u64;

fn client(fs: &mut Store) -> (Machine<'_>, u64, u64) {
    let mut env = environment(fs);
    assert!(env.iter().any(|v| v == "XDG_RUNTIME_DIR=/run/user/1000"));
    let mut m = Machine::new(fs, false);
    m.ip = Policy::Offline;
    m.start_display(&mut env).unwrap();
    assert!(env.iter().any(|v| v == "WAYLAND_DISPLAY=wayland-0"));
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    m.vm.write(p, ADDRESS).unwrap();
    m.vm.write(p + 64, b"/run/user/1000\0").unwrap();
    m.vm.write(p + 96, b"wayland-0\0").unwrap();
    let fd = m.network(41, [1, 0x80801, 0, 0, 0, 0]).unwrap();
    (m, p, fd)
}

#[test]
fn wayland_path_is_a_private_socket_with_consistent_metadata() {
    let mut fs = Store::new();
    let (mut m, p, socket) = client(&mut fs);
    let out = p + 256;
    assert_eq!(m.files(4, [p + 64, out, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(out + 24), Ok(0o40700 | (1000 << 32)));
    let dir = m.files(2, [p + 64, 0x10000, 0, 0, 0, 0]).unwrap();
    assert_eq!(m.files(269, [dir, p + 96, 2, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(262, [dir, p + 96, out, 0, 0, 0]), Ok(0));
    let inode = m.vm.word(out + 8).unwrap();
    assert_eq!(m.vm.word(out + 24).unwrap() & 0o170000, 0o140000);
    assert_eq!(m.files(332, [dir, p + 96, 0, 0x7ff, out, 0]), Ok(0));
    assert_eq!(m.vm.word(out + 32), Ok(inode));
    let count = m.files(217, [dir, out, 1024, 0, 0, 0]).unwrap();
    let records = m.vm.read(out, count as usize).unwrap();
    // The d_type byte precedes the name in each linux_dirent64.
    let socket_name = b"\x0cwayland-0\0";
    let offset = records
        .windows(socket_name.len())
        .position(|s| s == socket_name)
        .unwrap();
    assert_eq!(m.vm.word(out + offset as u64 - 18), Ok(inode));
    assert_eq!(m.network(42, [socket, p, LEN, 0, 0, 0]), Ok(0));
    m.service_display();

    let mut other = Store::new();
    let _ = environment(&mut other);
    let mut command = Machine::new(&mut other, false);
    let q = command.vm.allocate(4096, 4096, 3).unwrap();
    command.vm.write(q, ADDRESS).unwrap();
    let fd = command.network(41, [1, 1, 0, 0, 0, 0]).unwrap();
    assert_eq!(command.files(21, [q + 2, 0, 0, 0, 0, 0]), Err(2));
    assert_eq!(command.network(42, [fd, q, LEN, 0, 0, 0]), Err(2));
}

#[test]
fn socket_watch_requires_read_and_connect_requires_write() {
    let mut fs = Store::new();
    let (mut m, p, fd) = client(&mut fs);
    let path = p + 2;
    let out = p + 256;
    let watch = m.event_syscall(294, [0x80800, 0, 0, 0, 0, 0]).unwrap();
    const IN_ATTRIB: u64 = 4;
    const IN_ONLYDIR: u64 = 1 << 24;
    assert_eq!(
        m.event_syscall(254, [watch, path, IN_ATTRIB | IN_ONLYDIR, 0, 0, 0]),
        Err(20)
    );
    let observe = [watch, path, IN_ATTRIB, 0, 0, 0];
    let id = m.event_syscall(254, observe).unwrap();
    assert_eq!(m.files(90, [path, 0o400, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(0, [watch, out, 64, 0, 0, 0]), Ok(16));
    assert_eq!(m.vm.word(out), Ok(id | IN_ATTRIB << 32));
    assert_eq!(m.files(21, [path, 2, 0, 0, 0, 0]), Err(13));
    assert_eq!(m.network(42, [fd, p, LEN, 0, 0, 0]), Err(13));
    assert_eq!(m.files(90, [path, 0o200, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.event_syscall(254, observe), Err(13));
    assert_eq!(m.network(42, [fd, p, LEN, 0, 0, 0]), Ok(0));
}

#[test]
fn socket_checks_require_search_permission_on_the_session_directory() {
    let mut fs = Store::new();
    let (mut m, p, fd) = client(&mut fs);
    let watch = m.event_syscall(294, [0x800, 0, 0, 0, 0, 0]).unwrap();
    let path = p + 2;
    assert_eq!(m.files(90, [p + 64, 0o600, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(4, [path, p + 256, 0, 0, 0, 0]), Err(13));
    assert_eq!(m.files(21, [path, 0, 0, 0, 0, 0]), Err(13));
    assert_eq!(m.event_syscall(254, [watch, path, 4, 0, 0, 0]), Err(13));
    assert_eq!(m.network(42, [fd, p, LEN, 0, 0, 0]), Err(13));
    assert_eq!(m.files(90, [p + 64, 0o700, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.network(42, [fd, p, LEN, 0, 0, 0]), Ok(0));
}

fn lookup_call(m: &mut Machine<'_>, kind: u64, at: u64, path: &str, number: u64) -> Result<u64, i32> {
    let fd = m.network(41, [1, 0x80800 | kind, 0, 0, 0, 0]).unwrap();
    m.vm.write(at, &[1, 0]).unwrap();
    m.vm.write(at + 2, path.as_bytes()).unwrap();
    let result = m.network(number, [fd, at, 2 + path.len() as u64, 0, 0, 0]);
    m.files(3, [fd, 0, 0, 0, 0, 0]).unwrap();
    result
}

#[test]
fn lookup_connect_distinguishes_stale_missing_and_inaccessible_private_entries() {
    for kind in [1, 5] {
        let mut fs = Store::new();
        fs.insert("/tmp/file", alloc::vec![]);
        fs.insert("/tmp/readonly", alloc::vec![]);
        fs.modes.insert("/tmp/readonly".into(), 0o400);
        fs.mkdir_all("/tmp/denied");
        fs.modes.insert("/tmp/denied".into(), 0o600);
        fs.links.insert("/tmp/alias".into(), "file".into());
        fs.links.insert("/tmp/dangling".into(), "missing".into());
        fs.links.insert("/tmp/cycle".into(), "cycle".into());
        let mut m = Machine::new(&mut fs, false);
        let at = m.vm.allocate(4096, 4096, 3).unwrap();
        assert_eq!(lookup_call(&mut m, kind, at, "/tmp/stale", 49), Ok(0));
        for (path, code) in [
            ("/tmp/missing", 2),
            ("/tmp/dangling", 2),
            ("/tmp/missing/child", 2),
            ("/tmp/cycle", 40),
            ("/tmp/stale", 111),
            ("/tmp/file", 111),
            ("/tmp/alias", 111),
            ("/tmp", 111),
            ("/tmp/readonly", 13),
            ("/tmp/denied/absent", 13),
            ("/tmp/file/child", 20),
            ("/tmp/alias/", 20),
            ("/tmp/stale/child", 20),
        ] {
            assert_eq!(lookup_call(&mut m, kind, at, path, 42), Err(code), "{path}");
        }
    }
}

#[test]
fn lookup_bind_distinguishes_missing_and_non_directory_prefixes() {
    for kind in [1, 5] {
        let mut fs = Store::new();
        fs.insert("/tmp/file", alloc::vec![]);
        fs.modes.insert("/tmp/file".into(), 0o600);
        fs.mkdir_all("/tmp/denied");
        fs.modes.insert("/tmp/denied".into(), 0o600);
        let mut m = Machine::new(&mut fs, false);
        let at = m.vm.allocate(4096, 4096, 3).unwrap();
        assert_eq!(lookup_call(&mut m, kind, at, "/tmp/stale", 49), Ok(0));
        for (path, code) in [
            ("/tmp/absent/child", 2),
            ("/tmp/absent/", 2),
            ("/tmp/absent/.", 2),
            ("/tmp/stale/", 98),
            ("/tmp/denied/child", 13),
            ("/tmp/denied/absent/child", 13),
            ("/tmp/file/child", 20),
            ("/tmp/stale/child", 20),
            ("/tmp/file", 98),
        ] {
            assert_eq!(lookup_call(&mut m, kind, at, path, 49), Err(code), "{path}");
            assert!(!m.domain.contains(path));
            assert!(!m.domain.contains("/tmp/absent"));
        }
    }
}

#[test]
fn lookup_trailing_slash_never_connects_to_a_listener_or_enqueues_work() {
    for kind in [1, 5] {
        let mut fs = Store::new();
        let mut m = Machine::new(&mut fs, false);
        let at = m.vm.allocate(4096, 4096, 3).unwrap();
        let server = m.network(41, [1, 0x80800 | kind, 0, 0, 0, 0]).unwrap();
        let address = b"\x01\0/tmp/server\0";
        m.vm.write(at, address).unwrap();
        assert_eq!(m.network(49, [server, at, address.len() as u64, 0, 0, 0]), Ok(0));
        assert_eq!(m.network(50, [server, 1, 0, 0, 0, 0]), Ok(0));
        for path in ["/tmp/server/", "/tmp/server/."] {
            assert_eq!(lookup_call(&mut m, kind, at, path, 42), Err(20));
            assert_eq!(m.network(43, [server, 0, 0, 0, 0, 0]), Err(11));
        }
        assert_eq!(lookup_call(&mut m, kind, at, "/tmp/server", 42), Ok(0));
        assert!(m.network(43, [server, 0, 0, 0, 0, 0]).is_ok());
    }
}
