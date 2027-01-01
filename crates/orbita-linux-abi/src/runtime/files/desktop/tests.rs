//! Exercise actual descriptor/syscall dispatch, then inspect the borrowed
//! Orbita volume independently once control has returned to the desktop.
use super::*;

mod allocation;
mod handle;
mod timestamps;
mod rename;
mod reopen;
mod unlink;
use crate::store::Store;
use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};

fn desktop() -> MemoryVolume {
    let mut fs = MemoryVolume::new(
        VolumeId(7),
        BlockSize(512),
        512,
        FsCapabilities {
            block_size: BlockSize(512),
            features: &[],
        },
    );
    fs.create_dir_all("/home/user/sub").unwrap();
    fs.create_dir_all("/pkg").unwrap();
    fs.create_file_path("/home/user/seed", b"from-shell")
        .unwrap();
    fs.create_file_path("/pkg/hidden", b"system").unwrap();
    fs
}

fn process<'a>(root: &'a mut Store, fs: &'a mut MemoryVolume) -> (Machine<'a>, u64) {
    let mut m = Machine::new(root, false);
    let p = m.vm.allocate(4096, 4096, 3).unwrap();
    let mut env = vec!["PWD=/pkg".into(), "LANG=C".into(), "HOME=/root".into()];
    let view = DesktopFiles::bind(fs, 1000).unwrap();
    m.bind_files(view, "/home/user", &mut env);
    assert_eq!(env, ["LANG=C", "HOME=/home/user", "PWD=/home/user"]);
    m.vm.write(p, b"seed\0sub\0moved\0child\0").unwrap();
    (m, p)
}

#[test]
fn open_descriptions_and_failed_user_copies_share_the_native_inode() {
    let mut fs = desktop();
    let old = fs.file_version("/home/user/seed").unwrap();
    let mut root = Store::new();
    {
        let (mut m, p) = process(&mut root, &mut fs);
        let fd = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
        let dup = m.files(32, [fd, 0, 0, 0, 0, 0]).unwrap();
        let addr = p + 1024;
        assert_eq!(m.files(0, [dup, p + 4092, 10, 0, 0, 0]), Err(14));
        assert_eq!(m.files(0, [fd, addr, 5, 0, 0, 0]), Ok(5));
        assert_eq!(m.vm.read(addr, 5).unwrap(), b"from-");
        assert_eq!(m.files(1, [dup, p + 4094, 5, 0, 0, 0]), Err(14));
        assert_eq!(m.files(1, [dup, p + 15, 5, 0, 0, 0]), Ok(5));
        assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(10));
        assert_eq!(m.files(17, [fd, addr, 20, 0, 0, 0]), Ok(10));
        assert_eq!(m.vm.read(addr, 10).unwrap(), b"from-child");
        assert_eq!(m.files(77, [dup, 2 << 20, 0, 0, 0, 0]), Err(28));
        assert_eq!(m.files(74, [fd, 0, 0, 0, 0, 0]), Ok(0));
        assert!(!m.fs.has_file("/home/user/seed"));
    }
    assert_eq!(fs.read_file_path("/home/user/seed").unwrap(), b"from-child");
    assert_eq!(old.as_slice(), b"from-shell");
}

#[test]
fn rename_keeps_directory_cwd_children_and_dup_on_the_real_object() {
    let mut fs = desktop();
    fs.create_dir_all("/home/user/sub/child").unwrap();
    let mut root = Store::new();
    {
        let (mut m, p) = process(&mut root, &mut fs);
        let dir = m.files(2, [p + 5, 65536, 0, 0, 0, 0]).unwrap();
        let inner = m.files(257, [dir, p + 15, 65536, 0, 0, 0]).unwrap();
        let alias = m.files(32, [inner, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(81, [inner, 0, 0, 0, 0, 0]), Ok(0));
        m.vm.write(p + 128, b"/home/user/sub\0/home/user/moved\0")
            .unwrap();
        assert_eq!(m.files(82, [p + 128, p + 143, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.cwd, "/home/user/moved/child");
        let out = m.files(257, [alias, p, 66, 0o600, 0, 0]).unwrap();
        assert_eq!(m.files(1, [out, p + 15, 5, 0, 0, 0]), Ok(5));
        let addr = p + 256;
        assert_eq!(m.files(217, [inner, addr, 48, 0, 0, 0]), Ok(48));
        assert_eq!(m.files(217, [alias, addr, 24, 0, 0, 0]), Ok(24));
        assert_eq!(m.vm.read(addr + 19, 5).unwrap(), b"seed\0");
        assert_eq!(m.files(5, [out, addr + 64, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(addr).unwrap(), m.vm.word(addr + 72).unwrap());
        assert_eq!(m.files(81, [dir, 0, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.cwd, "/home/user/moved");
    }
    assert_eq!(
        fs.read_file_path("/home/user/moved/child/seed").unwrap(),
        b"child"
    );
}

#[test]
fn a_failed_open_never_truncates_or_creates_and_no_live_path_grants_system_access() {
    let mut fs = desktop();
    let mut root = Store::new();
    root.insert("/tmp/private", vec![7]);
    {
        let (mut m, p) = process(&mut root, &mut fs);
        m.vm.write(p + 64, b"../../pkg/hidden\0/tmp/private\0/home\0")
            .unwrap();
        assert_eq!(m.files(2, [p + 64, 0, 0, 0, 0, 0]), Err(2));
        assert_eq!(m.files(82, [p, p + 81, 0, 0, 0, 0]), Err(18));
        assert_eq!(m.files(86, [p + 81, p + 15, 0, 0, 0, 0]), Err(18));
        assert_eq!(m.files(88, [p + 81, p + 15, 0, 0, 0, 0]), Err(95));
        assert_eq!(m.files(84, [p + 94, 0, 0, 0, 0, 0]), Err(16));
        assert_eq!(m.files(82, [p + 94, p + 81, 0, 0, 0, 0]), Err(16));
        m.limits[7].0 = 3;
        assert_eq!(m.files(2, [p, 513, 0, 0, 0, 0]), Err(24));
        assert_eq!(m.files(2, [p + 15, 65, 0o600, 0, 0, 0]), Err(24));
    }
    assert_eq!(fs.read_file_path("/pkg/hidden").unwrap(), b"system");
    assert_eq!(fs.read_file_path("/home/user/seed").unwrap(), b"from-shell");
    assert_eq!(
        fs.read_file_path("/home/user/child"),
        Err(FsError::NotFound)
    );
}

#[test]
fn open_user_data_never_becomes_code_or_a_disconnected_shared_mapping() {
    let mut fs = desktop();
    let mut root = Store::new();
    let (mut m, p) = process(&mut root, &mut fs);
    let fd = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
    assert_eq!(m.mmap([0, 4096, 3, 1, fd, 0]), Err(19));
    assert_eq!(m.mmap([0, 4096, 5, 2, fd, 0]), Err(1));
    let ptr = m.mmap([0, 4096, 3, 2, fd, 0]).unwrap();
    assert_eq!(m.vm.read(ptr, 10).unwrap(), b"from-shell");
    assert_eq!(m.files(18, [fd, p + 15, 5, 5, 0, 0]), Ok(5));
    assert_eq!(m.vm.read(ptr, 10).unwrap(), b"from-shell");
    assert_eq!(m.files(17, [fd, p + 512, 10, 0, 0, 0]), Ok(10));
    assert_eq!(m.vm.read(p + 512, 10).unwrap(), b"from-child");
}

#[test]
fn malformed_removals_and_clipped_paths_cannot_target_a_different_object() {
    let mut fs = desktop();
    let mut root = Store::new();
    let (mut m, p) = process(&mut root, &mut fs);
    let fd = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
    let dir = m.files(2, [p + 5, 65536, 0, 0, 0, 0]).unwrap();
    assert_eq!(m.files(263, [fd, p + 4, 0, 0, 0, 0]), Err(2));
    assert_eq!(m.files(263, [dir, p + 4, 0x200, 0, 0, 0]), Err(2));
    assert_eq!(m.files(268, [fd, p + 4, 0, 0, 0, 0]), Err(2));
    assert_eq!(m.files(5, [fd, p + 512, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.word(p + 528).unwrap(), 1);
    assert_eq!(m.files(3, [fd, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(3, [dir, 0, 0, 0, 0, 0]), Ok(0));
    let x = p + 256;
    for (raw, call) in [
        ("absent/../seed", 87),
        ("seed/../seed", 87),
        ("seed/", 87),
        ("seed/.", 87),
        ("seed/.", 76),
        ("seed/", 76),
        ("seed/", 90),
        ("sub/.", 84),
        ("sub/x/..", 84),
    ] {
        m.vm.write(x, format!("{raw}\0").as_bytes()).unwrap();
        assert!(m.files(call, [x, 0, 0, 0, 0, 0]).is_err(), "{raw}: {call}");
    }
    assert_eq!(
        m.desktop_lookup("/home/user/seed", 6).unwrap().size_bytes,
        10
    );
    assert!(
        m.desktop_lookup("/home/user/sub", 1)
            .unwrap()
            .is_directory()
    );
    assert_eq!(m.files(87, [p, 0, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.files(84, [p + 5, 0, 0, 0, 0, 0]), Ok(0));
}

#[test]
fn statfs_and_fdinfo_refer_to_the_desktop_and_chmod_changes_reopening() {
    let mut fs = desktop();
    let native_inode = fs.stat_path("/home/user/seed").unwrap().inode.0;
    let mut root = Store::new();
    {
        let (mut m, p) = process(&mut root, &mut fs);
        let fd = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
        let addr = p + 512;
        assert_eq!(m.files(137, [p, addr, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(138, [fd, addr + 256, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.read(addr, 120), m.vm.read(addr + 256, 120));
        assert_eq!(m.vm.word(addr + 8), Ok(512));
        assert_eq!(m.vm.word(addr + 16), Ok(512));
        assert_eq!(m.vm.word(addr + 80), Ok(0x2e));
        let info = m.fd_snapshot(fd as i32).unwrap();
        let text = core::str::from_utf8(info.as_slice()).unwrap();
        assert!(text.contains(&format!("ino:\t{native_inode}\n")));
        assert_eq!(m.files(91, [fd, 0o4600, 0, 0, 0, 0]), Err(1));
        assert_eq!(m.files(91, [fd, 0o400, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(2, [p, 2, 0, 0, 0, 0]), Err(13));
        assert_eq!(m.files(21, [p, 2, 0, 0, 0, 0]), Err(13));
        assert_eq!(m.files(21, [p, 4, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(89, [p, addr, 8, 0, 0, 0]), Err(22));
        assert_eq!(m.files(90, [p, 0o640, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(21, [p, 2, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(285, [fd, 0, 0, 32, 0, 0]), Ok(0));
        assert_eq!(m.files(5, [fd, addr, 0, 0, 0, 0]), Ok(0));
        assert_eq!(m.vm.word(addr + 48), Ok(32));
        assert_eq!(m.files(132, [p, 0, 0, 0, 0, 0]), Ok(0));
        assert!(!m.fs.modes.contains_key("/home/user/seed"));
        assert!(!m.fs.times.contains_key("/home/user/seed"));
    }
    assert_eq!(
        fs.stat_path("/home/user/seed").unwrap().permissions.0,
        0o640
    );
}

#[test]
fn private_links_can_enter_the_home_but_never_replace_a_mounted_name() {
    let mut fs = desktop();
    let mut root = Store::new();
    root.insert("/tmp/shadow", b"overlay".to_vec());
    root.links
        .insert("/tmp/into".into(), "/home/user/seed".into());
    root.links
        .insert("/home/user/seed".into(), "/tmp/shadow".into());
    let (mut m, p) = process(&mut root, &mut fs);
    m.vm.write(p + 64, b"/tmp/into\0seed/../sub\0").unwrap();
    for ptr in [p, p + 64] {
        let fd = m.files(2, [ptr, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.files(0, [fd, p + 512, 32, 0, 0, 0]), Ok(10));
        assert_eq!(m.vm.read(p + 512, 10).unwrap(), b"from-shell");
    }
    assert_eq!(m.files(2, [p + 74, 0, 0, 0, 0, 0]), Err(20));
    assert_eq!(m.files(76, [p + 64, 4, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.fs.file("/tmp/shadow").unwrap().as_slice(), b"overlay");
    assert_eq!(
        m.desktop_lookup("/home/user/seed", 0).unwrap().size_bytes,
        4
    );
}
