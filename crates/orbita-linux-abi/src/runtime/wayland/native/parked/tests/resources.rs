//! Exercise the real descriptor dispatcher, stopped-root reader and
//! incremental scheduler borrows with immutable OrbitaFS file sources.
use super::*;
use crate::store::desktop::file::{TEST_ROOT, resources::Plan};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use orbita_fs::{FileSource, FsError};

#[cfg(all(feature = "source-origin", feature = "source-reexec"))]
mod origin;
#[cfg(feature = "source-resource-reuse")]
mod reuse;
#[cfg(feature = "source-resource-stats")]
mod stats;
#[cfg(feature = "source-tools")]
mod tools;

const PROGRAM: &str = "/programs/player";
const CONFIG: &str = "/programs/.player.files/launcher.conf";
const LOCALE: &str = "/programs/.player.files/locales/en-US.pak";

struct Source {
    bytes: Vec<u8>,
    reads: AtomicUsize,
    bad: AtomicBool,
}

impl FileSource for Source {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        panic!("no implicit whole-file load")
    }

    fn range_len(&self) -> Option<usize> { Some(self.bytes.len()) }
    fn range_failed(&self) -> bool { self.bad.load(Ordering::Relaxed) }

    fn read_at(&self, start: usize, out: &mut [u8]) -> Result<usize, FsError> {
        assert!(!out.is_empty() && out.len() <= 65536);
        out.copy_from_slice(&self.bytes[start..start + out.len()]);
        self.reads.fetch_add(out.len(), Ordering::Relaxed);
        Ok(out.len())
    }
}

fn source(fs: &mut MemoryVolume, path: &str, mode: u16, bytes: Vec<u8>) -> Arc<Source> {
    let input = Arc::new(Source {
        bytes, reads: AtomicUsize::new(0), bad: AtomicBool::new(false),
    });
    fs.install_source(path, input.bytes.len(), input.clone()).unwrap();
    fs.set_owner_path(path, 0, 0).unwrap();
    fs.set_permissions_path(path, InodePermissions(mode)).unwrap();
    input
}

fn inputs(fs: &mut MemoryVolume, config: &[u8]) -> (Arc<Source>, Arc<Source>) {
    TEST_ROOT.set(Some(4096));
    fs.create_dir_all("/programs/.player.files/locales").unwrap();
    fs.create_dir_all("/programs/.other.files").unwrap();
    for path in ["/programs/.player.files", "/programs/.player.files/locales", "/programs/.other.files"] {
        fs.set_owner_path(path, 0, 0).unwrap();
        fs.set_permissions_path(path, InodePermissions(0o555)).unwrap();
    }
    source(fs, PROGRAM, 0o555, vec![0x90; 4096]);
    source(fs, "/programs/other", 0o555, vec![0x41; 4096]);
    source(fs, "/programs/.other.files/launcher.conf", 0o444, b"other".to_vec());
    let short = source(fs, CONFIG, 0o444, config.to_vec());
    let mut bytes = vec![0x6b; 8192 + 3];
    bytes[..4096].fill(0x41);
    let pages = source(fs, LOCALE, 0o444, bytes);
    (short, pages)
}

fn plan(fs: &mut MemoryVolume) -> Plan {
    let list = vec![
        ("launcher.conf".into(), fs.file_source(CONFIG).unwrap()),
        ("locales/en-US.pak".into(), fs.file_source(LOCALE).unwrap()),
    ];
    Plan::new(fs, 1000, PROGRAM, list).unwrap()
}

fn admitted(fs: &mut MemoryVolume, folder: bool) -> ParkedDesktop {
    let mut w = if folder { window(fs) }
        else { ParkedDesktop::isolated(Desktop::command(&bundle(), &[], None).unwrap()) };
    let machine = &mut w.state().machine;
    let plan = plan(fs);
    let main = String::from(plan.path());
    machine.fs.insert(&main, vec![0x90; 4096]);
    machine.fs.links.insert("/proc/self/exe".into(), main);
    plan.install(&mut machine.fs).unwrap();
    machine.cwd = "/opt/player".into();
    w
}

fn put(m: &mut Machine<'_>, at: u64, name: &str) {
    m.vm.write(at, format!("{name}\0").as_bytes()).unwrap();
}

fn open(m: &mut Machine<'_>, at: u64, name: &str, flags: u64) -> Result<u64, i32> {
    put(m, at, name);
    m.files(2, [at, flags, 0, 0, 0, 0])
}

#[test]
fn literal_reads_are_local_to_the_selected_program_and_page_tails_are_zero() {
    let mut fs = workspace();
    let (short, pages) = inputs(&mut fs, b"channel=stable\n");
    let mut window = admitted(&mut fs, false);
    assert_eq!(short.reads.load(Ordering::Relaxed), 0);
    assert_eq!(pages.reads.load(Ordering::Relaxed), 0);
    window.enter(&mut fs, |app| {
        let m = &mut app.machine;
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        assert!(m.desktop_files.is_none());
        assert_eq!(m.fs.resolve("/proc/self/exe").unwrap(), "/opt/player/player");
        assert!(!m.fs.has_file("/usr/bin/launcher.conf"));
        for denied in ["/opt/other/launcher.conf", "/usr/bin/launcher.conf",
                       "/programs/.other.files/launcher.conf", "../player/launcher.conf",
                       "locales/../launcher.conf", "/opt//player/launcher.conf"] {
            assert!(open(m, p, denied, 0).is_err(), "{denied}");
        }
        m.fs.links.insert("/tmp/alias".into(), "/opt/player/launcher.conf".into());
        assert!(open(m, p, "/tmp/alias", 0).is_err());
        let metadata = open(m, p, "launcher.conf", 0x20_0000).unwrap();
        assert!(m.files(0, [metadata, p + 100, 1, 0, 0, 0]).is_err());
        assert_eq!(short.reads.load(Ordering::Relaxed), 0);
        #[cfg(feature = "source-outcome")]
        assert_eq!(m.fs.resources.as_ref().unwrap().counts(), [0; 5]);
        let fd = open(m, p, "./launcher.conf", 0).unwrap();
        #[cfg(feature = "source-outcome")]
        assert_eq!(m.fs.resources.as_ref().unwrap().counts(), [1, 0, 1, 0, 0]);
        assert_eq!(m.files(0, [fd, p + 100, 99, 0, 0, 0]), Ok(15));
        assert_eq!(m.vm.read(p + 100, 15).unwrap(), b"channel=stable\n");
        assert_eq!(m.files(17, [fd, p + 100, 6, 8, 0, 0]), Ok(6));
        assert_eq!(m.vm.read(p + 100, 6).unwrap(), b"stable");
        assert!(open(m, p, "/opt/player/launcher.conf", 0).is_ok());
        assert_eq!(short.reads.load(Ordering::Relaxed), 15);
        let dir = open(m, p, "locales", 0x10000).unwrap();
        put(m, p, "en-US.pak");
        let pak = m.files(257, [dir, p, 0, 0, 0, 0]).unwrap();
        assert_eq!(pages.reads.load(Ordering::Relaxed), 4096);
        let addr = m.mmap([0, 3, 1, 2, pak, 8192]).unwrap();
        assert_eq!(m.vm.read(addr, 6).unwrap(), [0x6b, 0x6b, 0x6b, 0, 0, 0]);
        assert!(m.vm.protect(addr, 4096, 5).is_err());
        assert!(!m.vm.executable_at(addr));
        for (rights, flags) in [(1, 3), (3, 1), (5, 1), (3, 2), (5, 2)] {
            assert!(m.mmap([0, 4096, rights, flags, pak, 0]).is_err());
        }
        assert!(m.mmap([0, 8192, 1, 2, pak, 8192]).is_err());
        assert_eq!(pages.reads.load(Ordering::Relaxed), 4099);
    }).unwrap();
    assert!(window.machine.resource_access.is_none());
    #[cfg(feature = "source-outcome")]
    assert_eq!(window.resource_counts(), [2, 2, 3, 21, 3]);
    let mut ordinary = Store::new();
    ordinary.insert("/opt/player/launcher.conf", Vec::new());
    assert!(!ordinary.immutable_path("/opt/player/launcher.conf"));
    assert!(!ordinary.data_file("/opt/player/launcher.conf"));
}

#[test]
fn readonly_shared_ranges_retain_their_file_offset_but_never_become_writable_or_code() {
    let mut fs = workspace();
    let (_, pages) = inputs(&mut fs, b"data");
    admitted(&mut fs, false).enter(&mut fs, |app| {
        let m = &mut app.machine;
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        let fd = open(m, p, "locales/en-US.pak", 0).unwrap();
        let start = m.mmap([0, 4096, 1, 1, fd, 0]).unwrap();
        let tail = m.mmap([0, 3, 1, 1, fd, 8192]).unwrap();
        let repeated = m.mmap([0, 3, 1, 1, fd, 8192]).unwrap();
        assert_eq!(m.vm.read(start, 5).unwrap(), [0x41; 5]);
        assert_eq!(m.files(3, [fd, 0, 0, 0, 0, 0]), Ok(0));
        let reads = pages.reads.load(Ordering::Relaxed);
        for page in [tail, repeated] {
            assert_eq!(m.vm.read(page, 5).unwrap(), [0x6b, 0x6b, 0x6b, 0, 0]);
            assert!(m.vm.protect(page, 4096, 3).is_err());
            assert!(m.vm.protect(page, 4096, 5).is_err());
            assert!(m.vm.write(page, &[1]).is_err());
            assert_eq!(m.msync(page, 4096, 4), Ok(0));
        }
        assert_eq!(pages.reads.load(Ordering::Relaxed), reads);
        assert!(!m.fs.files.contains_key("/opt/player/locales/en-US.pak"));
    }).unwrap();
}

#[test]
fn write_link_execute_and_namespace_replacement_remain_forbidden() {
    let mut fs = workspace();
    let (short, _) = inputs(&mut fs, b"data");
    admitted(&mut fs, false).enter(&mut fs, |app| {
        let m = &mut app.machine;
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        for flags in [1, 2, 64, 512, 1024, 0x20_0002, 0x20_0200] {
            assert!(open(m, p, "launcher.conf", flags).is_err());
        }
        assert!(open(m, p, "new.dat", 64).is_err());
        put(m, p, "launcher.conf");
        put(m, p + 150, "/tmp/copy");
        for (nr, b) in [(82, p + 150), (86, p + 150), (87, 0), (90, 0o777), (76, 0)] {
            assert!(m.files(nr, [p, b, 0, 0, 0, 0]).is_err(), "syscall {nr}");
        }
        assert!(m.fs.code_file("/opt/player/launcher.conf", false).is_err());
        assert!(m.fs.code_file("/opt/player/launcher.conf", true).is_err());
        assert!(m.fs.promote("/opt/player/launcher.conf").is_err());
        assert_eq!(short.reads.load(Ordering::Relaxed), 0);
        for path in ["/opt", "/opt/player", "/opt/player/locales"] {
            put(m, p, path);
            assert!(m.files(82, [p, p + 150, 0, 0, 0, 0]).is_err());
            assert!(m.files(90, [p, 0o777, 0, 0, 0, 0]).is_err());
        }
        assert!(open(m, p, "/usr/bin/local.dat", 66).is_ok());
    }).unwrap();
}

#[test]
fn every_reopen_rechecks_exact_volume_identity_permissions_and_frozen_owner() {
    for operation in 0..7 {
        let mut fs = workspace();
        let (short, _) = inputs(&mut fs, b"data");
        let mut window = admitted(&mut fs, false);
        let p = window.enter(&mut fs, |app| {
            let m = &mut app.machine;
            let p = m.vm.allocate(4096, 4096, 3).unwrap();
            open(m, p, "launcher.conf", 0).unwrap();
            p
        }).unwrap();
        match operation {
            0 => fs.set_permissions_path(CONFIG, InodePermissions(0o444 | 0o100)).unwrap(),
            1 => fs.set_owner_path(CONFIG, 1000, 1000).unwrap(),
            2 => { source(&mut fs, CONFIG, 0o444, b"data".to_vec()); }
            3 => { source(&mut fs, PROGRAM, 0o555, vec![0x90; 4096]); }
            4 => fs.set_permissions_path("/programs/.player.files", InodePermissions(0o700)).unwrap(),
            5 => short.bad.store(true, Ordering::Relaxed),
            6 => TEST_ROOT.set(Some(8192)),
            _ => unreachable!(),
        }
        let reopened = window.enter(&mut fs, |app| open(&mut app.machine, p, "launcher.conf", 0)).unwrap();
        assert!(reopened.is_err(), "operation {operation}");
        assert_eq!(short.reads.load(Ordering::Relaxed), 4);
    }
    TEST_ROOT.set(Some(4096));
}

#[test]
fn a_selected_home_is_independent_and_never_widens_the_readonly_grant() {
    let mut fs = workspace();
    inputs(&mut fs, b"data");
    let mut window = admitted(&mut fs, true);
    window.enter(&mut fs, |app| {
        let m = &mut app.machine;
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        assert!(open(m, p, "launcher.conf", 0).is_ok());
        assert!(open(m, p, "/home/user/seed", 0).is_ok());
        assert!(open(m, p, "/home/user/private", 0).is_err());
    }).unwrap();
    assert!(window.machine.desktop_files.is_none());
    assert!(window.machine.resource_access.is_none());
    fs.set_permissions_path(CONFIG, InodePermissions(0)).unwrap();
    assert!(matches!(window.enter(&mut fs, |_| ()), Err(WindowFailure::Revoked)));
}

#[test]
fn an_alias_other_owner_wrong_extension_or_code_header_never_yields_data() {
    for bytes in [b"\x7fELF".as_slice(), b"#!", b"ORBIMG3", b"MZ"] {
        let mut fs = workspace();
        inputs(&mut fs, bytes);
        let checked = fs.file_source(CONFIG).unwrap();
        for name in ["../launcher.conf", "launcher.so", "x/y/z.pak", ".bad.conf", "/launcher.conf"] {
            assert!(Plan::new(&mut fs, 1000, PROGRAM, vec![(name.into(), checked.clone())]).is_err());
        }
        let other = fs.file_source("/programs/.other.files/launcher.conf").unwrap();
        assert!(Plan::new(&mut fs, 1000, PROGRAM, vec![("launcher.conf".into(), other)]).is_err());
        assert!(Plan::new(&mut fs, 1001, PROGRAM, vec![("launcher.conf".into(), checked)]).is_err());
        admitted(&mut fs, false).enter(&mut fs, |app| {
            let m = &mut app.machine;
            let p = m.vm.allocate(4096, 4096, 3).unwrap();
            assert!(open(m, p, "launcher.conf", 0).is_err());
            assert!(open(m, p, "launcher.conf", 0).is_err());
        }).unwrap();
    }
}
