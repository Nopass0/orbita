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
            let first = m.demand_mapping(fd as i32, 0, 12288, 1, 2, 0).unwrap().unwrap();
            assert_eq!(first.len(), 8195);
            let again = m.demand_mapping(fd as i32, 0, 12288, 1, 2, 0).unwrap().unwrap();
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
            assert_eq!(pages.reads.load(Ordering::Relaxed), 8195 + 3 + 2);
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
        assert_eq!(pages.reads.load(Ordering::Relaxed), 2 * 8195 + 5);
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
            assert!(m.mmap([0, 8195, 1, 2, fd, 0]).is_err(), "change {change}");
        }).unwrap();
        assert_eq!(pages.reads.load(Ordering::Relaxed), 8195);
    }
    TEST_ROOT.set(Some(4096));
}
