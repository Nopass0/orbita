use super::*;
use crate::{
    context::Registers,
    memory::PAGE,
    prelude::*,
    store::{
        Store,
        pending::{Member, Reader},
    },
};
use alloc::rc::Rc;
use core::{cell::Cell, ops::Range};

const PRIVATE: u64 = 2;
const FIXED: u64 = 16;
const PATH: &[u8] = b"/libtest\0";
const N: usize = 4 * PAGE as usize;

fn call(m: &mut Machine<'_>, nr: u64, args: [u64; 6]) -> Result<u64> {
    m.syscall(
        &mut Registers {
            rax: nr,
            ..Default::default()
        },
        args,
    )
}

#[derive(Default)]
struct Source {
    dead: Cell<bool>,
    fail: Cell<bool>,
    pages: Cell<usize>,
    full: Cell<usize>,
}
impl Reader for Source {
    fn failed(&self) -> bool {
        self.dead.get()
    }
    fn load(
        &self,
        name: &str,
        range: Range<usize>,
        rights: Option<u32>,
    ) -> Result<Option<Vec<u8>>> {
        assert_eq!(name, "/libtest");
        assert!(range.start <= range.end && range.end <= N);
        if self.fail.get() || self.failed() {
            self.dead.set(true);
            return Err(5);
        }
        if let Some(p) = rights {
            if p != 5 || range.start < PAGE as usize {
                return Ok(None);
            }
            self.pages.set(self.pages.get() + 1);
        } else if range.len() == N {
            self.full.set(self.full.get() + 1);
        }
        Ok(Some(
            range.map(|i| (i / PAGE as usize + 11) as u8).collect(),
        ))
    }
}

fn fixture(fs: &mut Store) -> (Machine<'_>, Rc<Source>, u64, u64) {
    let source = Rc::new(Source::default());
    fs.pending.owner = Some(source.clone());
    fs.pending.files.insert(
        "/libtest".into(),
        Rc::new(Member::new("/libtest".into(), N, source.clone())),
    );
    let mut m = Machine::new(fs, false);
    let ptr = m.vm.allocate(PAGE, PAGE, 3).unwrap();
    m.vm.write(ptr, PATH).unwrap();
    let fd = call(&mut m, 2, [ptr, 0, 0, 0, 0, 0]).unwrap();
    (m, source, ptr, fd)
}

#[test]
fn private_maps_and_reads_use_the_real_dispatcher_and_keep_descriptor_state() {
    let mut fs = Store::new();
    let (mut m, source, p, fd) = fixture(&mut fs);
    let dst = p + 128;
    assert_eq!(call(&mut m, 5, [fd, dst, 0, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.read(dst + 48, 8).unwrap(), (N as u64).to_le_bytes());
    assert_eq!(call(&mut m, 0, [fd, dst, 17, 0, 0, 0]), Ok(17));
    assert_eq!(m.vm.read(dst, 17).unwrap(), [11; 17]);
    assert_eq!(call(&mut m, 17, [fd, dst, 1, 2 * PAGE, 0, 0]), Ok(1));
    assert_eq!(m.vm.read(dst, 1).unwrap(), [13]);
    assert_eq!(call(&mut m, 8, [fd, 0, 1, 0, 0, 0]), Ok(17));
    assert_eq!(call(&mut m, 8, [fd, 0, 2, 0, 0, 0]), Ok(N as u64));
    assert_eq!(source.full.get(), 0);
    let addr = call(&mut m, 9, [0, PAGE, 5, PRIVATE, fd, PAGE]).unwrap();
    assert!(m.vm.executable_at(addr));
    assert_eq!(m.vm.write(addr, b"x"), Err(14));
    assert_eq!(m.vm.read(addr, 1).unwrap(), [12]);
    assert_eq!(
        call(&mut m, 9, [addr, PAGE, 5, PRIVATE | FIXED, fd, 2 * PAGE]),
        Ok(addr)
    );
    assert_eq!(m.vm.read(addr, 1).unwrap(), [13]);
    assert_eq!(
        call(&mut m, 9, [addr, PAGE, 7, PRIVATE | FIXED, fd, 0]),
        Err(13)
    );
    let path_only = call(&mut m, 2, [p, 0x20_0000, 0, 0, 0, 0]).unwrap();
    assert_eq!(
        call(&mut m, 9, [addr, PAGE, 5, PRIVATE | FIXED, path_only, PAGE]),
        Err(9)
    );
    assert_eq!(call(&mut m, 11, [addr, PAGE, 0, 0, 0, 0]), Ok(0));
    assert!(m.vm.read(addr, 1).is_err());
    assert_eq!((source.pages.get(), source.full.get()), (2, 0));
}

#[test]
fn cached_member_is_reused_only_for_the_authorized_owner() {
    let mut fs = Store::new();
    let (mut m, source, p, fd) = fixture(&mut fs);
    let full = m.file_data(fd as i32).unwrap();
    assert_eq!((full.len(), source.full.get()), (N, 1));
    source.fail.set(true);
    assert_eq!(call(&mut m, 17, [fd, p, 1, PAGE, 0, 0]), Ok(1));
    assert_eq!(m.vm.read(p, 1).unwrap(), [12]);
    assert!(!source.failed());
    source.dead.set(true);
    assert_eq!(call(&mut m, 17, [fd, p, 1, 0, 0, 0]), Err(5));
    assert_eq!(m.vm.read(p, 1).unwrap(), [12]);
    assert_eq!(
        call(&mut m, 9, [p, PAGE, 5, PRIVATE | FIXED, fd, PAGE]),
        Err(5)
    );
    assert_eq!(m.vm.read(p, 1).unwrap(), [12]);
    assert_eq!(m.fs.promote("/libtest"), Err(5));
    assert!(m.fs.pending.files.contains_key("/libtest"));
    assert!(!m.fs.files.contains_key("/libtest"));
}

#[test]
fn retired_descriptor_can_read_its_own_complete_bytes_and_seek_after_replacement() {
    let mut fs = Store::new();
    let (mut m, source, p, fd) = fixture(&mut fs);
    assert_eq!(call(&mut m, 87, [p, 0, 0, 0, 0, 0]), Ok(0));
    m.fs.insert("/libtest", vec![99; 1]);
    assert_eq!(call(&mut m, 8, [fd, 0, 2, 0, 0, 0]), Ok(N as u64));
    assert_eq!(source.full.get(), 0);
    let old = m.file_data(fd as i32).unwrap();
    assert_eq!((old[0], old.len()), (11, N));
    assert_eq!(source.full.get(), 1);
    let addr = call(&mut m, 9, [0, PAGE, 5, PRIVATE, fd, PAGE]).unwrap();
    assert_eq!(m.vm.read(addr, 1).unwrap(), [12]);
    assert_eq!((source.pages.get(), source.full.get()), (0, 1));
    assert_eq!(m.fs.file("/libtest").unwrap()[0], 99);
}

#[test]
fn changed_files_never_reuse_a_stale_source_or_a_previous_mapping() {
    let mut fs = Store::new();
    let (mut m, source, p, fd) = fixture(&mut fs);
    let addr = call(&mut m, 9, [0, PAGE, 5, PRIVATE, fd, PAGE]).unwrap();
    let rw = call(&mut m, 2, [p, 2, 0, 0, 0, 0]).unwrap();
    assert_eq!(source.full.get(), 1);
    assert!(m.fs.pending.files.is_empty());
    m.vm.write(p + 64, b"x").unwrap();
    assert_eq!(call(&mut m, 18, [rw, p + 64, 1, PAGE, 0, 0]), Ok(1));
    assert_eq!(m.vm.read(addr, 1).unwrap(), [12]);
    let other = call(&mut m, 9, [0, PAGE, 5, PRIVATE, fd, PAGE]).unwrap();
    assert_eq!(m.vm.read(other, 1).unwrap(), b"x");
    assert_eq!(source.pages.get(), 1);
}

#[test]
fn rename_unlink_and_replacement_follow_the_held_inode_until_the_last_close() {
    let mut fs = Store::new();
    let (mut m, source, p, fd) = fixture(&mut fs);
    m.vm.write(p + 32, b"/moved\0").unwrap();
    assert_eq!(call(&mut m, 82, [p, p + 32, 0, 0, 0, 0]), Ok(0));
    assert_eq!(call(&mut m, 2, [p, 0, 0, 0, 0, 0]), Err(2));
    let alias = call(&mut m, 2, [p + 32, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!(call(&mut m, 87, [p + 32, 0, 0, 0, 0, 0]), Ok(0));
    m.fs.insert("/moved", vec![42; N]);
    for original in [alias, fd] {
        let addr = call(&mut m, 9, [0, PAGE, 5, PRIVATE, original, PAGE]).unwrap();
        assert_eq!(m.vm.read(addr, 1).unwrap(), [12]);
        assert_eq!(call(&mut m, 3, [original, 0, 0, 0, 0, 0]), Ok(0));
    }
    assert_eq!(source.full.get(), 0);
    assert_eq!(source.pages.get(), 2);
    assert_eq!(m.fs.file("/moved").unwrap()[0], 42);
    m.locks.collect(&mut m.fs, true);
    assert!(m.fs.pending.files.is_empty());
}

#[test]
fn source_failure_precedes_fixed_writeback_and_never_advances_a_read_cursor() {
    let mut fs = Store::new();
    let (mut m, source, p, fd) = fixture(&mut fs);
    let dst = p + 64;
    m.vm.write(dst, b"keep").unwrap();
    source.fail.set(true);
    assert_eq!(
        call(&mut m, 9, [p, PAGE, 5, PRIVATE | FIXED, fd, PAGE]),
        Err(5)
    );
    assert_eq!(m.vm.read(dst, 4).unwrap(), b"keep");
    assert_eq!(call(&mut m, 0, [fd, dst, 4, 0, 0, 0]), Err(5));
    assert_eq!(m.vm.read(dst, 4).unwrap(), b"keep");
    assert_eq!(call(&mut m, 8, [fd, 0, 1, 0, 0, 0]), Ok(0));
    assert_eq!(m.vm.write(p, b"k"), Ok(()));
    assert!(!m.vm.executable_at(p));
    assert!(m.fs.pending.failed());
    assert_eq!(source.full.get(), 0);
    assert!(
        m.resume(&mut Registers::default())
            .unwrap_err()
            .contains("verification failed")
    );
}

#[test]
fn shared_mapping_uses_one_complete_verified_member_and_existing_writeback() {
    let mut fs = Store::new();
    let (mut m, source, _, fd) = fixture(&mut fs);
    let addr = call(&mut m, 9, [0, PAGE, 1, 1, fd, PAGE]).unwrap();
    assert_eq!(m.vm.read(addr, 1).unwrap(), [12]);
    assert_eq!(source.full.get(), 1);
    assert_eq!(source.pages.get(), 0);
    assert!(m.fs.pending.files.is_empty());
    assert_eq!(call(&mut m, 9, [0, PAGE, 3, 1, fd, PAGE]), Err(13));
}

#[cfg(not(target_os = "orbita"))]
mod original;

#[test]
fn a_private_desktop_mapping_never_selects_a_pending_member_with_the_same_name() {
    use orbita_fs::{BlockSize, DesktopFiles, FsCapabilities, MemoryVolume, VolumeId};
    let mut fs = Store::new();
    let source = Rc::new(Source::default());
    fs.pending.owner = Some(source.clone());
    fs.pending.files.insert(
        "/home/user/seed".into(),
        Rc::new(Member::new("/libtest".into(), N, source.clone())),
    );
    let mut home = MemoryVolume::new(
        VolumeId(1),
        BlockSize(512),
        512,
        FsCapabilities {
            block_size: BlockSize(512),
            features: &[],
        },
    );
    home.create_dir_all("/home/user").unwrap();
    home.create_file_path("/home/user/seed", b"native").unwrap();
    let mut m = Machine::new(&mut fs, false);
    m.bind_files(
        DesktopFiles::bind(&mut home, 1000).unwrap(),
        "/home/user",
        &mut Vec::new(),
    );
    let p = m.vm.allocate(PAGE, PAGE, 3).unwrap();
    m.vm.write(p, b"seed\0").unwrap();
    let fd = call(&mut m, 2, [p, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!(call(&mut m, 17, [fd, p + 64, 10, 0, 0, 0]), Ok(6));
    assert_eq!(m.vm.read(p + 64, 6).unwrap(), b"native");
    for rights in [1, 3] {
        let ptr = call(&mut m, 9, [0, PAGE, rights, PRIVATE, fd, 0]).unwrap();
        assert_eq!(m.vm.read(ptr, 6).unwrap(), b"native");
        assert!(!m.vm.executable_at(ptr));
    }
    assert_eq!(call(&mut m, 9, [0, PAGE, 5, PRIVATE, fd, 0]), Err(1));
    assert_eq!(source.pages.get(), 0);
    assert_eq!(source.full.get(), 0);
    assert!(m.fs.pending.files.contains_key("/home/user/seed"));
}
