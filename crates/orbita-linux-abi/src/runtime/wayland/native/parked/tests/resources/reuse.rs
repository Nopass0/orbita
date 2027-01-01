use super::*;
use alloc::rc::Rc;

const NAME: &str = "locales/en-US.pak";
const KEY: &str = "/opt/player/locales/en-US.pak";

#[test]
fn repeat_borrows_the_same_input_but_mappings_keep_private_permissions_and_eof() {
    for folder in [false, true] {
        let mut fs = workspace();
        let (_, pages) = inputs(&mut fs, b"data");
        let mut w = admitted(&mut fs, folder);
        assert_eq!(pages.reads.load(Ordering::Relaxed), 0);
        let weak = w.enter(&mut fs, |app| {
            let m = &mut app.machine;
            let p = m.vm.allocate(4096, 4096, 3).unwrap();
            let fd = open(m, p, NAME, 0).unwrap();
            assert_eq!(pages.reads.load(Ordering::Relaxed), 4096);
            let (first, a) = m.demand_mapping(fd as i32, 0, 12288, 1, 2, 0).unwrap().unwrap();
            assert_eq!(first.len(), 8195);
            let (again, b) = m.demand_mapping(fd as i32, 0, 12288, 1, 2, 0).unwrap().unwrap();
            assert_eq!((a, b), (0, 0));
            assert!(Rc::ptr_eq(&first, &again));
            assert_eq!(Rc::strong_count(&first), 3);
            assert_eq!(pages.reads.load(Ordering::Relaxed), 8195);
            for kind in [1, 2] {
                let a = m.mmap([0, 8195, 1, kind, fd, 0]).unwrap();
                assert_eq!(m.vm.read(a + 8192, 4).unwrap(), [0x6b, 0x6b, 0x6b, 0]);
                assert!(!m.vm.executable_at(a));
                assert!(m.vm.protect(a, 4096, 5).is_err());
                assert!(m.vm.write(a, &[77]).is_err());
                for rights in [3, 5] {
                    assert!(m.mmap([0, 8195, rights, kind, fd, 0]).is_err());
                }
            }
            assert_eq!(pages.reads.load(Ordering::Relaxed), 8195);
            let a = m.mmap([0, 3, 1, 2, fd, 8192]).unwrap();
            assert_eq!(m.vm.read(a, 4).unwrap(), [0x6b, 0x6b, 0x6b, 0]);
            assert_eq!(m.files(17, [fd, p, 2, 4096, 0, 0]), Ok(2));
            assert_eq!(m.vm.read(p, 2).unwrap(), [0x6b; 2]);
            assert_eq!(pages.reads.load(Ordering::Relaxed), 8195);
            assert!(m.fs.promote(KEY).is_err());
            assert!(m.fs.code_file(KEY, true).is_err());
            Rc::downgrade(&first)
        }).unwrap();
        assert_eq!(weak.strong_count(), 1);
        drop(w);
        assert!(weak.upgrade().is_none());
        let mut other = admitted(&mut fs, false);
        other.enter(&mut fs, |app| {
            let m = &mut app.machine;
            let p = m.vm.allocate(4096, 4096, 3).unwrap();
            let fd = open(m, p, NAME, 0).unwrap();
            m.mmap([0, 8195, 1, 2, fd, 0]).unwrap();
        }).unwrap();
        assert_eq!(pages.reads.load(Ordering::Relaxed), 2 * 8195);
    }
}

#[test]
fn changing_version_owner_or_authority_denies_an_already_open_descriptor() {
    for change in 0..9 {
        let mut fs = workspace();
        let (_, pages) = inputs(&mut fs, b"data");
        let mut w = admitted(&mut fs, false);
        let fd = w.enter(&mut fs, |app| {
            let m = &mut app.machine;
            let p = m.vm.allocate(4096, 4096, 3).unwrap();
            let fd = open(m, p, NAME, 0).unwrap();
            m.mmap([0, 8195, 1, 2, fd, 0]).unwrap();
            fd
        }).unwrap();
        assert_eq!(pages.reads.load(Ordering::Relaxed), 8195);
        match change {
            0 => fs.set_owner_path(LOCALE, 1000, 1000).unwrap(),
            1 => fs.set_permissions_path(LOCALE, InodePermissions(0o555)).unwrap(),
            2 => { source(&mut fs, LOCALE, 0o444, vec![9; 8195]); }
            3 => { source(&mut fs, PROGRAM, 0o555, vec![0x90; 4096]); }
            4 => fs.set_permissions_path("/programs/.player.files", InodePermissions(0o700)).unwrap(),
            5 => pages.bad.store(true, Ordering::Relaxed),
            6 => TEST_ROOT.set(Some(8192)),
            7 => {
                let other = admitted(&mut fs, false);
                let foreign = other.machine.fs.pending.files[KEY].clone();
                w.state().machine.fs.pending.files.insert(KEY.into(), foreign);
            }
            8 => { w.state().machine.fs.modes.insert(KEY.into(), 0o555); }
            _ => unreachable!(),
        }
        w.enter(&mut fs, |app| {
            let m = &mut app.machine;
            let p = m.vm.allocate(4096, 4096, 3).unwrap();
            assert!(m.files(17, [fd, p, 1, 4096, 0, 0]).is_err(), "read {change}");
            assert!(m.mmap([0, 3, 1, 2, fd, 8192]).is_err(), "range {change}");
            assert!(m.mmap([0, 8195, 1, 2, fd, 0]).is_err(), "change {change}");
        }).unwrap();
        assert_eq!(pages.reads.load(Ordering::Relaxed), 8195);
    }
    TEST_ROOT.set(Some(4096));
}

#[test]
fn a_retained_range_keeps_its_original_offset_and_cannot_expose_a_neighboring_page() {
    let mut volume = workspace();
    let (_, source) = inputs(&mut volume, b"data");
    let mut window = admitted(&mut volume, false);
    window.enter(&mut volume, |app| {
        let m = &mut app.machine;
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let fd = open(m, p, NAME, 0).unwrap();
        let (whole, offset) = m.demand_mapping(fd as i32, 0, 12288, 1, 2, 0).unwrap().unwrap();
        assert_eq!(offset, 0);
        for kind in [1, 2] {
            for (from, first) in [(0, 0x41), (4096, 0x6b), (8192, 0x6b)] {
                let (input, skip) = m.demand_mapping(fd as i32, from, 4096, 1, kind, 0).unwrap().unwrap();
                assert!(Rc::ptr_eq(&input, &whole));
                assert_eq!(skip, from);
                let start = m.mmap([0, 4096, 1, kind, fd, from]).unwrap();
                assert_eq!(m.vm.read(start, 3).unwrap(), [first; 3]);
                assert_eq!(m.vm.read(start + 4095, 1).unwrap(), [if from == 8192 { 0 } else { first }]);
                assert!(!m.vm.executable_at(start));
                assert!(m.vm.write(start, &[0xff]).is_err());
                assert!(m.vm.protect(start, 4096, 5).is_err());
            }
        }
        assert_eq!(m.files(17, [fd, p, 4, 4094, 0, 0]), Ok(4));
        assert_eq!(m.vm.read(p, 4).unwrap(), [0x41, 0x41, 0x6b, 0x6b]);
        assert_eq!(m.files(17, [fd, p, 4, 8194, 0, 0]), Ok(1));
        assert_eq!(m.files(17, [fd, u64::MAX, 1, 8195, 0, 0]), Ok(0));
        assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(0));
        assert_eq!(source.reads.load(Ordering::Relaxed), 8195);
    }).unwrap();
}

#[test]
fn a_cached_ordinary_file_keeps_its_read_limit_and_cursor_on_failed_delivery() {
    let mut volume = MemoryVolume::new(
        VolumeId(7), BlockSize(4096), 4096, FsCapabilities { block_size: BlockSize(4096), features: &[] },
    );
    volume.create_dir_all("/home/user").unwrap();
    inputs(&mut volume, b"data");
    let limit = crate::runtime::MAX_IO;
    let total = limit + 37;
    let pages = source(&mut volume, LOCALE, 0o444, vec![0x6b; total]);
    let mut window = admitted(&mut volume, false);
    window.enter(&mut volume, |app| {
        let m = &mut app.machine;
        let p = m.vm.allocate(limit as u64 + 4096, 4096, 3).unwrap();
        let fd = open(m, p, NAME, 0).unwrap();
        let mapped = m.mmap([0, total as u64, 1, 2, fd, 0]).unwrap();
        assert_eq!(m.vm.read(mapped + total as u64 - 1, 2).unwrap(), [0x6b, 0]);
        assert_eq!(m.files(0, [fd, u64::MAX, 2, 0, 0, 0]), Err(14));
        assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(0, [fd, p, u64::MAX, 0, 0, 0]), Ok(limit as u64));
        assert_eq!(m.files(0, [fd, p, u64::MAX, 0, 0, 0]), Ok(37));
        assert_eq!(m.files(0, [fd, u64::MAX, u64::MAX, 0, 0, 0]), Ok(0));
        assert_eq!(m.files(8, [fd, 0, 1, 0, 0, 0]), Ok(total as u64));
        assert_eq!(pages.reads.load(Ordering::Relaxed), total);
        #[cfg(feature = "source-outcome")]
        assert_eq!(m.fs.resources.as_ref().unwrap().counts(), [1, 1, 1, total as u64, total as u64]);
    }).unwrap();
}
