use super::*;
mod dates;
use crate::{AccessRequest, DesktopFiles, InodePermissions};

const FILE: &str = "/home/user/example";

fn restore(dev: &mut Disk) -> (OrbitaDiskFs, MemoryVolume) {
    let mut disk = OrbitaDiskFs::mount(dev).unwrap();
    let mut next = ram();
    assert_eq!(
        disk.restore_mirror(dev, &mut next, ROOTS, include).failed,
        0
    );
    next.select_desktop_home(1000, [0; 16], false).unwrap();
    (disk, next)
}

fn set_mode(mem: &mut MemoryVolume, name: &str, mode: u16) {
    let mut home = DesktopFiles::bind(mem, 1000).unwrap();
    let h = home
        .open(name, AccessRequest::READ, None, false, false, false)
        .unwrap();
    home.chmod(h, mode).unwrap();
}

fn sync(disk: &mut OrbitaDiskFs, dev: &mut Disk, mem: &mut MemoryVolume) {
    for _ in 0..32 {
        let report = disk.poll_desktop_mirror(dev, mem, 4);
        assert_eq!(report.failed, 0);
        if !report.pending {
            return;
        }
    }
    panic!("mirror did not finish");
}

fn seeded() -> (Disk, OrbitaDiskFs, MemoryVolume) {
    let (mut dev, mut disk, _) = setup();
    assert!(disk.write_file(&mut dev, FILE, b"example source"));
    let (disk, mem) = restore(&mut dev);
    (dev, disk, mem)
}

#[test]
fn owner_execute_and_revocation_survive_cold_remount() {
    let (mut dev, mut disk, mut mem) = seeded();
    for bits in [0o700, 0o600, 0o755, 0o644, 0o000] {
        set_mode(&mut mem, FILE, bits);
        sync(&mut disk, &mut dev, &mut mem);
        (disk, mem) = restore(&mut dev);
        let m = mem.stat_path(FILE).unwrap();
        assert_eq!(m.permissions, InodePermissions(bits));
        assert_eq!(m.mode.0, 0o100000 | u32::from(bits));
        assert_eq!(m.uid, 1000);
        let home = DesktopFiles::bind(&mut mem, 1000).unwrap();
        assert_eq!(
            home.lookup(FILE, AccessRequest::EXECUTE).is_ok(),
            bits & 0o100 != 0
        );
    }
}

#[test]
fn permission_is_atomic_with_data_and_raw_replacement_never_inherits_execute() {
    let (mut dev, mut disk, mut mem) = seeded();
    set_mode(&mut mem, FILE, 0o700);
    sync(&mut disk, &mut dev, &mut mem);
    let stored = *disk.find_inode(FILE).unwrap();
    assert_eq!(stored.home_mode, Some(0o700));
    let mut bytes = encode_inode(&stored);
    for offset in [4, 8, 12, 72, 76, 84, 86, 88, 96] {
        bytes[offset] ^= 1;
        assert_eq!(decode_inode(&bytes).home_mode, None, "offset {offset}");
        bytes[offset] ^= 1;
    }
    assert!(disk.write_file(&mut dev, FILE, b"plain data"));
    let (_, mem) = restore(&mut dev);
    assert_eq!(
        mem.stat_path(FILE).unwrap().permissions,
        InodePermissions(0o644)
    );
}

#[test]
fn names_do_not_grant_execution_or_leak_special_bits() {
    let (mut dev, mut disk, mut mem) = seeded();
    let long = alloc::format!("/home/user/{}ORBMODE1", "a".repeat(114));
    {
        let mut home = DesktopFiles::bind(&mut mem, 1000).unwrap();
        home.open(&long, AccessRequest::WRITE, Some(0o600), true, false, false)
            .unwrap();
    }
    sync(&mut disk, &mut dev, &mut mem);
    let mut raw = *disk.find_inode(&long).unwrap();
    assert_eq!(raw.home_mode, None);
    raw.home_mode = Some(0o700);
    assert_eq!(decode_inode(&encode_inode(&raw)).home_mode, None);
    let mut file = *disk.find_inode(FILE).unwrap();
    file.home_mode = Some(0o4700);
    assert_eq!(decode_inode(&encode_inode(&file)).home_mode, None);
    let (_, mem) = restore(&mut dev);
    assert_eq!(mem.stat_path(&long).unwrap().permissions.0 & 0o111, 0);
}
