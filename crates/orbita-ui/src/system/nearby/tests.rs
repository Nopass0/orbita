use super::*;
use crate::system::ShellPort;
use alloc::{format, vec};
use orbita_mobile::nearby::Mode;

fn port(name: &str, slot: u8) -> ShellPort {
    let mut sys = ShellPort::demo("Orbita", "Virtual display");
    let link = sys.attach_nearby();
    link.configure(Some(Mode::Usb), name).unwrap();
    // Broker v1: host-generation one, cable-generation two, both VMs online.
    let mut bytes = Vec::from(&b"ONR1\0\0\x07\0\x01\0\0\0\0\0\0\0"[..]);
    bytes.extend_from_slice(&[slot, 1, 1, 2, 0, 0, 0]);
    link.input(&bytes);
    sys
}

fn advance(a: &mut ShellPort, b: &mut ShellPort) {
    for _ in 0..5 {
        let one = a.nearby().unwrap();
        let two = b.nearby().unwrap();
        one.poll(10, |bytes| {
            two.input(bytes);
            true
        });
        two.poll(10, |bytes| {
            one.input(bytes);
            true
        });
    }
}

#[test]
fn nearby_two_private_volumes_require_acceptance_and_rename_existing_files() {
    let mut a = port("One", 0);
    let mut b = port("Two", 1);
    advance(&mut a, &mut b);
    let filename = "pair.csv";
    let source = "/home/user/pair.csv";
    let existing = format!("{DOWNLOADS}/{filename}");
    a.write_file(source, b"1,2,3").unwrap();
    b.write_file(&existing, b"old").unwrap();
    assert_eq!(send_file(&mut a, source).unwrap(), filename);
    a.write_file(source, b"changed").unwrap();
    advance(&mut a, &mut b);
    assert!(save_received(&mut b).is_err());
    assert!(b.read_file(source).is_err());
    assert_eq!(b.read_file(&existing).unwrap(), b"old");
    b.nearby().unwrap().accept().unwrap();
    advance(&mut a, &mut b);
    let received = save_received(&mut b).unwrap();
    assert_eq!(received, format!("{DOWNLOADS}/pair (2).csv"));
    assert_eq!(b.read_file(&received).unwrap(), b"1,2,3");
    assert!(save_received(&mut b).is_err());
    assert_eq!(b.read_file(&existing).unwrap(), b"old");
    advance(&mut a, &mut b);
    assert_eq!(a.nearby().unwrap().status().state, State::Sent);
    assert_eq!(a.read_file(source).unwrap(), b"changed");
    assert!(a.read_file(&received).is_err());
}

#[test]
fn nearby_an_alias_or_hidden_component_cannot_supply_a_file() {
    let mut a = port("One", 0);
    let mut b = port("Two", 1);
    advance(&mut a, &mut b);
    let path = "/home/user/only";
    a.write_file(path, b"test").unwrap();
    a.fs.create_symlink_path("/home/user/link", path).unwrap();
    a.fs.create_hard_link_path(path, "/home/user/other")
        .unwrap();
    a.write_file("/home/user/.private", b"private").unwrap();
    for denied in [
        "/etc/config",
        "/home/user/../etc/config",
        "/home/user/Android/test",
        "/home/user/.private",
        "/home/user//only",
        "/home/user/link",
        path,
        "/home/user/other",
    ] {
        assert!(send_file(&mut a, denied).is_err(), "{denied}");
    }
    advance(&mut a, &mut b);
    assert_eq!(b.nearby().unwrap().status().state, State::Idle);
}

#[test]
fn nearby_store_refuses_parent_aliases_and_invalid_names_without_overwriting_links() {
    use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};
    let mut sys = ShellPort::demo("Test", "test");
    let path = format!("{DOWNLOADS}/name");
    sys.fs
        .create_symlink_path(&path, "/home/user/not_created")
        .unwrap();
    assert_eq!(
        store_copy(&mut sys.fs, "name", b"copy").unwrap(),
        format!("{DOWNLOADS}/name (2)")
    );
    assert!(sys.read_file("/home/user/not_created").is_err());
    for invalid in ["../file", "name/other", ".secret", "x\u{202e}pdf"] {
        assert!(store_copy(&mut sys.fs, invalid, b"no").is_err());
    }
    assert!(store_copy(&mut sys.fs, "big", &vec![0; nearby::MAX_BYTES + 1]).is_err());
    let block = BlockSize(4096);
    let mut fs = MemoryVolume::new(
        VolumeId(1),
        block,
        4096,
        FsCapabilities {
            block_size: block,
            features: &[],
        },
    );
    fs.create_dir_all("/home/user").unwrap();
    fs.create_dir_all("/redirect").unwrap();
    fs.create_symlink_path(DOWNLOADS, "/redirect").unwrap();
    assert!(store_copy(&mut fs, "doc", b"copy").is_err());
    assert!(fs.stat_path("/redirect/doc").is_err());
}

#[test]
fn nearby_conflicts_with_long_unicode_names_fit_orbitafs_directory_entries() {
    let mut sys = ShellPort::demo("Test", "test");
    let filename = format!("{}.jpg", "中".repeat(50));
    let first = store_copy(&mut sys.fs, &filename, b"one").unwrap();
    let second = store_copy(&mut sys.fs, &filename, b"two").unwrap();
    for path in [&first, &second] {
        assert!(path.rsplit('/').next().unwrap().len() <= 56);
        assert!(path.ends_with(".jpg"));
    }
    assert!(second.ends_with(" (2).jpg"));
    assert_eq!(sys.read_file(&first).unwrap(), b"one");
    assert_eq!(sys.read_file(&second).unwrap(), b"two");
}
