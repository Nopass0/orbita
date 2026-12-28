//! The actual ORBIMG3 loader, session reader, and host page backend.
use super::*;
use crate::profile::{COMMAND, LibraryLaunch, Telegram, TelegramSectors};
use alloc::sync::Arc;
use core::sync::atomic::{AtomicUsize, Ordering};
use std::fs;

#[cfg(feature = "demand-borrow")]
#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn borrowed_verified_blocks_recheck_owner_and_retain_no_device_aliases() {
    use core::sync::atomic::AtomicBool;
    struct Lease(fs::File, Arc<AtomicBool>);
    impl TelegramSectors for Lease {
        fn active(&self) -> bool {
            self.1.load(Ordering::Relaxed)
        }
        fn file_len(&mut self) -> core::result::Result<u64, &'static str> {
            self.0.file_len()
        }
        fn read_sectors(
            &mut self,
            off: u64,
            dst: &mut [u8],
        ) -> core::result::Result<usize, &'static str> {
            self.0.read_sectors(off, dst)
        }
    }
    let active = Arc::new(AtomicBool::new(true));
    let launch = finish(
        LibraryLaunch::open_cluster(Lease(fs::File::open(medium()).unwrap(), active.clone()))
            .unwrap(),
        (203, 52_965_888),
    );
    let traffic = launch.traffic();
    let mut fs = launch.test_mount().unwrap();
    let mut m = Machine::new(&mut fs, false);
    m.load(&[COMMAND.into()], &[]).unwrap();
    let base = m.vm.primary_base();
    let at = base + (64 << 20) - base % (16 * PAGE);
    let before = traffic.reads();
    assert_eq!(traffic.borrowed(), (0, 0, 0));
    assert!(m.vm.fault_primary(at + 9 * PAGE, 20));
    assert_eq!(traffic.borrowed(), (1, 16, 0));
    assert_eq!(traffic.reads().0, before.0 + 1);
    let after = traffic.reads();
    let file = m.fs.primary_plan(COMMAND).unwrap().unwrap().file.clone();
    let original = file.read((at - base) as usize, 65536).unwrap();
    assert_eq!(m.vm.read(at, 65536).unwrap(), original);
    assert!(m.vm.executable_at(at));
    assert!(m.vm.writable(at, 1).is_err());
    let adjacent = at + 16 * PAGE;
    let mut published = false;
    let offset = (at - base) as usize;
    for range in [
        offset..offset,
        offset + 1..offset + 4096,
        offset..offset + 17 * 4096,
        offset..usize::MAX,
    ] {
        assert!(
            file.visit_primary(range, &mut |_| {
                published = true;
                Ok(1)
            })
            .is_err()
        );
    }
    assert!(!published);
    assert_eq!(traffic.reads(), after);
    active.store(false, Ordering::Relaxed);
    assert!(!m.vm.fault_primary(adjacent, 20));
    active.store(true, Ordering::Relaxed);
    assert!(!m.vm.fault_primary(adjacent, 20));
    assert!(!m.vm.executable_at(adjacent));
    assert_eq!(traffic.reads(), after);
    assert_eq!(traffic.borrowed(), (1, 16, 0));
    assert!(m.fs.pending.failed());
}

#[cfg(feature = "demand-borrow")]
#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn borrowed_split_page_rejects_corruption_in_the_second_block_before_commit() {
    let count = Arc::new(AtomicUsize::new(0));
    let launch = finish(
        LibraryLaunch::open_cluster(Fault {
            file: fs::File::open(medium()).unwrap(),
            count: count.clone(),
        })
        .unwrap(),
        (203, 52_965_888),
    );
    let traffic = launch.traffic();
    let mut fs = launch.test_mount().unwrap();
    let mut m = Machine::new(&mut fs, false);
    m.load(&[COMMAND.into()], &[]).unwrap();
    let base = m.vm.primary_base();
    let origin = 75_679_744u64;
    let page =
        |off: u64| base + crate::memory::down((origin + off).next_multiple_of(256 << 10) - origin);
    let before = traffic.reads();
    let good = page(32 << 20);
    assert!(m.vm.fault_primary(good, 20));
    assert_eq!(traffic.borrowed(), (0, 0, 1));
    assert!(m.vm.executable_at(good));
    assert_eq!(traffic.reads().0, before.0 + 2);
    let bad = page(96 << 20);
    count.store(2, Ordering::Relaxed);
    assert!(!m.vm.fault_primary(bad, 20));
    assert!(!m.vm.executable_at(bad));
    assert!(m.fs.pending.failed());
    assert_eq!(traffic.borrowed(), (0, 0, 1));
    assert_eq!(traffic.reads().0, before.0 + 4);
    assert_eq!(traffic.primary().0, 3);
}

fn medium() -> std::ffi::OsString {
    std::env::var_os("ORBITA_TELEGRAM_READY").unwrap()
}

fn read<R: TelegramSectors + Send + 'static>(disk: R) -> LibraryLaunch<R> {
    finish(
        LibraryLaunch::open_primary(disk).unwrap(),
        (566, 148_123_136),
    )
}

#[cfg(feature = "demand-readonly")]
fn read_data() -> LibraryLaunch<fs::File> {
    let source = LibraryLaunch::open_readonly(fs::File::open(medium()).unwrap()).unwrap();
    finish(source, (203, 52_965_888))
}

fn finish<R: TelegramSectors + Send + 'static>(
    mut source: LibraryLaunch<R>,
    required: (u64, u64),
) -> LibraryLaunch<R> {
    let traffic = source.traffic();
    let initial = traffic.reads();
    let mut previous = initial;
    assert!(source.icon().is_none());
    loop {
        let done = source.step().unwrap();
        let now = traffic.reads();
        assert!(now.0 <= previous.0 + 1);
        previous = now;
        if done {
            break;
        }
    }
    assert_eq!(source.progress(), 100);
    assert_eq!(source.icon().unwrap().len(), 21_447);
    assert_eq!(initial, (136, 35_425_280));
    assert_eq!(previous, required);
    assert_eq!(traffic.primary(), (0, 0, 0, 0));
    std::println!("inventory={initial:?} required={previous:?}");
    source
}

#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn desktop_entry_keeps_the_immutable_primary_deferred() {
    let launch = read(fs::File::open(medium()).unwrap());
    let traffic = launch.traffic();
    let desktop = launch.launch(None).unwrap();
    assert!(traffic.reads().1 < 160 << 20);
    assert_eq!(traffic.reads(), (567, 148_385_792));
    assert_eq!(traffic.primary(), (2, 0, 0, 262_656));
    std::println!(
        "desktop_entry={:?} primary={:?}",
        traffic.reads(),
        traffic.primary()
    );
    drop(desktop);
}

#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn every_primary_page_and_permission_matches_the_fully_verified_loader() {
    compare(read(fs::File::open(medium()).unwrap()), false);
}

#[cfg(feature = "demand-readonly")]
#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn every_readonly_page_and_permission_matches_the_fully_verified_loader() {
    compare(read_data(), true);
}

fn compare(launch: LibraryLaunch<fs::File>, readonly: bool) {
    let traffic = launch.traffic();
    let required = traffic.reads().1;
    let mut fs = launch.test_mount().unwrap();
    assert_eq!(fs.pending.files.len(), 387);
    assert!(!fs.files.contains_key(COMMAND));
    let mut m = Machine::new(&mut fs, false);
    let registers = m.load(&[COMMAND.into()], &[]).unwrap();
    assert!(m.vm.executable_at(registers.rip));
    assert!(m.fs.primary_plan(COMMAND).unwrap().is_some());
    assert!(traffic.reads().1 < 160 << 20);
    let prepared = traffic.reads();

    // A separate full check supplies the oracle and contributes no reads
    // to the measured reader.
    let mut full = Telegram::new(Arc::new(fs::read(medium()).unwrap())).unwrap();
    while !full.check_block().unwrap() {}
    let oracle = full.mount().unwrap();
    let file = oracle.file(COMMAND).unwrap();
    let image = Image::parse(&file).unwrap();
    let (text, entry) = image.primary_text().unwrap();
    let mut control = Memory::default();
    let loaded = image.load(&file, &mut control).unwrap();
    let base = loaded.base;
    assert_eq!(loaded.end, m.brk_min);
    assert!(m.vm.executable_at(base + entry as u64));
    assert!(m.vm.executable_at(loaded.phdr));
    let mut misses = 0;
    let mut resident = 0;
    let mut pages = 0;
    let data = if readonly {
        image.primary_data().unwrap().1
    } else {
        0..0
    };
    let mut data_pages = 0;
    for at in (base..loaded.end).step_by(PAGE as usize) {
        let pos = at - base;
        if pos < text.end as u64 {
            if m.vm.executable_at(at) {
                resident += 1;
                assert!(m.vm.resolve_primary(at, 4).is_err());
            } else {
                assert!(m.vm.resolve_primary(at, 6).is_err());
                m.vm.resolve_primary(at + 7, if pos % (2 * PAGE) == 0 { 4 } else { 20 })
                    .unwrap();
                misses += 1;
            }
        } else if data.contains(&(pos as usize)) {
            let before = traffic.reads();
            assert!(!m.vm.fault_primary(at, 6));
            assert!(!m.vm.fault_primary(at, 20));
            assert!(m.vm.prepare_primary_pc(at).is_err());
            assert_eq!(traffic.reads(), before);
            m.vm.resolve_primary(at + 3, 4).unwrap();
            assert!(!m.vm.executable_at(at));
            assert!(m.vm.writable(at, 1).is_err());
            data_pages += 1;
        }
        assert_eq!(
            m.vm.read(at, PAGE as usize).unwrap(),
            control.read(at, PAGE as usize).unwrap()
        );
        assert_eq!(m.vm.executable_at(at), control.executable_at(at));
        assert_eq!(
            m.vm.writable(at, PAGE as usize),
            control.writable(at, PAGE as usize)
        );
        pages += 1;
    }
    assert_eq!((pages, resident + misses), (67_792, 40_923));
    assert_eq!(misses, 40_921);
    assert_eq!(
        traffic.primary(),
        (40_923 + data_pages, 0, 0, traffic.reads().1 - required)
    );
    assert_eq!(data_pages, if readonly { 23_427 } else { 0 });
    #[cfg(feature = "demand-readonly")]
    assert_eq!(traffic.readonly(), (data_pages, 0));
    assert!(traffic.reads().1 < Telegram::volume_len().unwrap());
    std::println!(
        "prepared={prepared:?} pages={pages} resident_rx={resident} misses={misses} final={:?}",
        traffic.reads()
    );
}

#[cfg(feature = "demand-readonly")]
#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn denied_instruction_and_unmapped_read_retire_only_the_faulting_child() {
    use crate::kernel::PrimaryFault;
    let launch = read_data();
    let traffic = launch.traffic();
    let mut fs = launch.test_mount().unwrap();
    let mut m = Machine::new(&mut fs, false);
    m.metrics = Some(Box::default());
    let mut regs = m.load(&[COMMAND.into()], &[]).unwrap();
    let status = m.vm.allocate(PAGE, PAGE, 3).unwrap();
    let entry = regs.rip;
    let text = m.vm.primary_base() + (64 << 20);
    let data = m.vm.primary_base() + (192 << 20);
    let before = traffic.reads();
    for (addr, error) in [(data, 20), (text, 4)] {
        let id = m.fork_process(&regs, [17, 0, 0, 0, 0, 0]).unwrap();
        regs.rax = id;
        m.rotate(&mut regs, false).unwrap();
        assert_eq!((m.family.pid(), regs.rax), (id, 0));
        if error == 4 {
            m.vm.release(addr, PAGE).unwrap();
        }
        assert_eq!(m.primary_fault(addr, error), PrimaryFault::Denied);
        regs.rip = addr;
        regs.rax = 231;
        assert_eq!(m.retire_faulted_child(&mut regs), Ok(true));
        assert_eq!((m.family.pid(), regs.rip, regs.rax), (1, entry, id));
        assert_eq!(m.wait4([id, status, 0, 0, 0, 0]), Ok(id));
        assert_eq!(m.vm.word(status), Ok(11));
        assert_eq!(m.wait4([id, 0, 0, 0, 0, 0]), Err(10));
        assert_eq!(traffic.reads(), before);
        assert!(m.vm.executable_at(entry));
    }
    assert_eq!(m.metrics.as_ref().unwrap().child_faults, 2);
    assert_eq!(m.primary_fault(data, 20), PrimaryFault::Denied);
    assert_eq!(m.retire_faulted_child(&mut regs), Ok(false));
    assert_eq!(m.primary_fault(text, 20), PrimaryFault::Resolved);
    assert_eq!(m.primary_fault(data, 4), PrimaryFault::Resolved);
    assert!(m.vm.executable_at(text) && !m.vm.executable_at(data));
    assert_eq!(m.primary_fault(text, 20), PrimaryFault::Failed);
    assert_eq!(m.primary_fault(data, 20), PrimaryFault::Failed);
    assert_eq!(m.primary_fault(data, 21), PrimaryFault::Failed);
}

#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn failed_child_digest_cannot_turn_into_a_waitable_signal_even_on_a_later_hole() {
    use crate::kernel::PrimaryFault;
    let count = Arc::new(AtomicUsize::new(0));
    let launch = read(Fault {
        file: fs::File::open(medium()).unwrap(),
        count: count.clone(),
    });
    let traffic = launch.traffic();
    let mut fs = launch.test_mount().unwrap();
    let mut m = Machine::new(&mut fs, false);
    m.metrics = Some(Box::default());
    let mut regs = m.load(&[COMMAND.into()], &[]).unwrap();
    let at = m.vm.primary_base() + (32 << 20);
    let id = m.fork_process(&regs, [17, 0, 0, 0, 0, 0]).unwrap();
    regs.rax = id;
    m.rotate(&mut regs, false).unwrap();
    let before = traffic.reads();
    count.store(1, Ordering::Relaxed);
    assert_eq!(m.primary_fault(at, 20), PrimaryFault::Failed);
    assert!(m.fs.pending.failed() && !m.vm.executable_at(at));
    m.vm.release(at, PAGE).unwrap();
    assert_eq!(m.primary_fault(at, 4), PrimaryFault::Failed);
    assert_eq!(traffic.reads().0, before.0 + 1);
    assert_eq!(m.metrics.as_ref().unwrap().child_faults, 0);
    assert_eq!((m.family.pid(), m.family.count(), m.exit), (id, 1, None));
}

struct Fault {
    file: fs::File,
    count: Arc<AtomicUsize>,
}

impl TelegramSectors for Fault {
    fn file_len(&mut self) -> core::result::Result<u64, &'static str> {
        self.file.file_len()
    }

    fn read_sectors(
        &mut self,
        off: u64,
        dst: &mut [u8],
    ) -> core::result::Result<usize, &'static str> {
        let size = self.file.read_sectors(off, dst)?;
        if self.count.load(Ordering::Relaxed) > 0 && self.count.fetch_sub(1, Ordering::Relaxed) == 1
        {
            dst[size / 2] ^= 1;
        }
        Ok(size)
    }
}

#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn corruption_in_the_second_block_of_a_primary_page_keeps_it_inaccessible() {
    let count = Arc::new(AtomicUsize::new(0));
    let launch = read(Fault {
        file: fs::File::open(medium()).unwrap(),
        count: count.clone(),
    });
    let traffic = launch.traffic();
    let mut fs = launch.test_mount().unwrap();
    let mut m = Machine::new(&mut fs, false);
    m.load(&[COMMAND.into()], &[]).unwrap();
    let base = m.vm.primary_base();
    // This page spans two cold digest blocks, far from headers and entry.
    let image_start = 75_679_744u64;
    let boundary = (image_start + (32 << 20)).next_multiple_of(256 << 10) - image_start;
    let at = base + crate::memory::down(boundary);
    assert_ne!(at, base + boundary);
    assert!(!m.vm.executable_at(at));
    let before = traffic.reads();
    count.store(2, Ordering::Relaxed);
    assert_eq!(m.vm.resolve_primary(at, 20), Err(5));
    assert!(!m.vm.executable_at(at));
    assert_eq!(traffic.reads().0, before.0 + 2);
    assert_eq!(m.vm.resolve_primary(at, 4), Err(5));
    assert_eq!(m.vm.protect(at, PAGE, 3), Err(5));
    assert_eq!(m.vm.write(at, b"x"), Err(14));
    assert_eq!(traffic.reads().0, before.0 + 2);
    assert!(m.fs.pending.failed());
}

#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn a_replaced_primary_cannot_reuse_the_pinned_plan() {
    let launch = read(fs::File::open(medium()).unwrap());
    let traffic = launch.traffic();
    let mut fs = launch.test_mount().unwrap();
    let initial = traffic.reads();
    fs.insert(COMMAND, vec![0; 4096]);
    let mut m = Machine::new(&mut fs, false);
    assert!(m.load(&[COMMAND.into()], &[]).is_err());
    assert!(!m.vm.has_primary());
    assert_eq!(traffic.reads(), initial);
}

#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn syscall_fork_mprotect_munmap_and_map_fixed_keep_deferred_pages_private() {
    let launch = read(fs::File::open(medium()).unwrap());
    let traffic = launch.traffic();
    let mut fs = launch.test_mount().unwrap();
    let mut m = Machine::new(&mut fs, false);
    let mut regs = m.load(&[COMMAND.into()], &[]).unwrap();
    let at = m.vm.primary_base() + (64 << 20);
    let unmap = at + PAGE;
    let replace = at + 2 * PAGE;
    let write = at + 3 * PAGE;
    let mut call = |m: &mut Machine<'_>, nr, args| {
        regs.rax = nr;
        m.syscall(&mut regs, args)
    };
    let initial = traffic.reads();
    assert!(call(&mut m, 10, [at, PAGE, 7, 0, 0, 0]).is_err());
    assert!(!m.vm.fault_primary(at, 6));
    assert!(!m.vm.fault_primary(at, 21));
    assert_eq!(traffic.reads(), initial);
    assert!(m.vm.fault_primary(at, 20));
    let original = m.vm.read(at, 8).unwrap();
    let before_fork = traffic.reads();
    let child = call(&mut m, 57, [0; 6]).unwrap();
    let mut saved = Registers {
        rax: child,
        ..Default::default()
    };
    m.rotate(&mut saved, false).unwrap();
    assert_eq!((m.family.pid(), saved.rax), (child, 0));
    assert_eq!(traffic.reads(), before_fork);
    assert_eq!(call(&mut m, 10, [at, PAGE, 3, 0, 0, 0]), Ok(0));
    m.vm.write(at, &[original[0] ^ 0xff]).unwrap();
    assert!(!m.vm.executable_at(at));
    assert_eq!(call(&mut m, 11, [unmap, PAGE, 0, 0, 0, 0]), Ok(0));
    assert!(!m.vm.fault_primary(unmap, 20));
    assert_eq!(
        call(&mut m, 9, [replace, PAGE, 3, 0x32, u64::MAX, 0]),
        Ok(replace)
    );
    assert_eq!(m.vm.read(replace, 4).unwrap(), [0; 4]);
    assert!(!m.vm.fault_primary(replace, 4));
    assert_eq!(call(&mut m, 10, [write, PAGE, 3, 0, 0, 0]), Ok(0));
    m.vm.writable(write, 1).unwrap();
    assert!(!m.vm.executable_at(write));
    m.exit = Some(0);
    m.rotate(&mut saved, false).unwrap();
    assert_eq!(m.family.pid(), 1);
    assert_eq!(m.vm.read(at, 8).unwrap(), original);
    assert!(m.vm.executable_at(at) && m.vm.writable(at, 1).is_err());
    for address in [unmap, replace, write] {
        assert!(!m.vm.executable_at(address));
        assert!(m.vm.fault_primary(address, 4));
        assert!(m.vm.executable_at(address) && m.vm.writable(address, 1).is_err());
    }
    let (pages, reads, fetches, issued) = traffic.primary();
    assert_eq!((pages, reads, fetches), (7, 3, 1));
    assert_eq!(issued, traffic.reads().1 - 148_123_136);
}

#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn proc_self_exec_keeps_the_checked_plan_only_for_the_original_member() {
    let launch = read(fs::File::open(medium()).unwrap());
    let traffic = launch.traffic();
    let mut fs = launch.test_mount().unwrap();
    let mut m = Machine::new(&mut fs, false);
    let mut regs = m.load(&[COMMAND.into()], &[]).unwrap();
    let p = m.vm.allocate(PAGE, PAGE, 3).unwrap();
    m.vm.write(p, b"/proc/self/exe\0").unwrap();
    m.vm.put(p + 128, p).unwrap();
    let base = m.vm.primary_base();
    let at = base + (48 << 20);
    assert!(m.vm.fault_primary(at, 20));
    let original = m.vm.read(at, 8).unwrap();
    let child = m.fork_process(&regs, [17, 0, 0, 0, 0, 0]).unwrap();
    regs.rax = child;
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.family.pid(), child);

    // The child's private writes must never enter a later exec.
    m.vm.protect(at, PAGE, 3).unwrap();
    m.vm.write(at, &[original[0] ^ 0xff]).unwrap();
    let before = traffic.reads();
    assert_eq!(m.execve(&mut regs, p, p + 128, 0), Ok(0));
    assert_eq!(m.fs.resolve("/proc/self/exe").unwrap(), COMMAND);
    assert!(m.vm.executable_at(regs.rip));
    assert!(!m.vm.executable_at(at));
    assert!(m.vm.fault_primary(at, 20));
    assert_eq!(m.vm.read(at, 8).unwrap(), original);
    assert_eq!(traffic.reads(), before);
    std::println!("reexec={:?} before={before:?}", traffic.reads());
    m.exit = Some(0);
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.family.pid(), 1);
    assert_eq!(m.vm.read(at, 8).unwrap(), original);

    // A bad interpreter must still restore the caller, including its plan.
    let interpreter =
        m.fs.primary_plan(COMMAND)
            .unwrap()
            .unwrap()
            .image
            .interpreter
            .clone()
            .unwrap();
    let interpreter = m.fs.resolve(&interpreter).unwrap();
    let loader = m.fs.file(&interpreter).unwrap();
    m.fs.insert(&interpreter, vec![0; 64]);
    let pc = regs.rip;
    assert_eq!(m.execve(&mut regs, p, 0, 0), Err(8));
    assert_eq!(regs.rip, pc);
    assert!(m.vm.executable_at(at));
    assert_eq!(m.vm.read(at, 8).unwrap(), original);
    m.fs.files.insert(interpreter, loader);

    // A replacement at the same name must take the regular parser, never
    // the stored executable. Rejected code leaves the old process intact.
    m.fs.insert(COMMAND, vec![0; 64]);
    assert!(m.fs.primary_plan(COMMAND).unwrap().is_none());
    assert_eq!(m.execve(&mut regs, p, 0, 0), Err(8));
    assert_eq!(m.vm.read(at, 8).unwrap(), original);
    assert_eq!(traffic.reads(), before);
}

#[cfg(feature = "demand-readonly")]
#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn desktop_entry_does_not_read_the_executable_or_full_readonly_section() {
    let launch = read_data();
    let traffic = launch.traffic();
    let desktop = launch.launch(None).unwrap();
    std::println!(
        "desktop_entry={:?} primary={:?} readonly={:?}",
        traffic.reads(),
        traffic.primary(),
        traffic.readonly()
    );
    assert_eq!(traffic.reads(), (204, 53_228_544));
    assert_eq!(traffic.primary(), (2, 0, 0, 262_656));
    assert_eq!(traffic.readonly(), (0, 0));
    drop(desktop);
}

#[cfg(feature = "demand-readonly")]
#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn readonly_icon_hash_failure_is_terminal_even_for_a_late_block() {
    let count = Arc::new(AtomicUsize::new(0));
    let mut launch = LibraryLaunch::open_readonly(Fault {
        file: fs::File::open(medium()).unwrap(),
        count: count.clone(),
    })
    .unwrap();
    // The RX tail occupies one digest block. The PNG spans the next two
    // selected blocks. The third transfer corrupts the end of the icon.
    count.store(3, Ordering::Relaxed);
    assert_eq!(launch.step(), Ok(false));
    assert_eq!(launch.step(), Ok(false));
    assert!(launch.icon().is_none());
    assert!(launch.step().is_err());
    let before = launch.traffic().reads();
    assert!(launch.icon().is_none());
    assert!(launch.step().is_err());
    assert_eq!(launch.traffic().reads(), before);
    assert!(launch.launch(None).is_err());
}

#[cfg(feature = "demand-cluster")]
#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn cluster_reads_one_cold_block_per_full_group_and_two_only_for_a_crossing_page() {
    let launch = finish(
        LibraryLaunch::open_cluster(fs::File::open(medium()).unwrap()).unwrap(),
        (203, 52_965_888),
    );
    let traffic = launch.traffic();
    let mut fs = launch.test_mount().unwrap();
    let mut m = Machine::new(&mut fs, false);
    m.load(&[COMMAND.into()], &[]).unwrap();
    let base = m.vm.primary_base();
    let skew = base % (16 * PAGE);
    let file = m.fs.primary_plan(COMMAND).unwrap().unwrap().file.clone();
    assert_eq!(traffic.clusters(), (0, 0, 0));
    for (offset, error) in [(64u64 << 20, 20), (192u64 << 20, 4)] {
        let offset = offset - skew;
        let prev = traffic.reads();
        assert!(m.vm.fault_primary(base + offset + 3 * PAGE, error));
        assert_eq!(traffic.reads(), (prev.0 + 1, prev.1 + 262_656));
        let after = traffic.reads();
        let original = file.read(offset as usize, 65_536).unwrap();
        assert_eq!(m.vm.read(base + offset, 65_536).unwrap(), original);
        for i in 0..16 {
            let address = base + offset + i * PAGE;
            assert_eq!(m.vm.executable_at(address), error == 20);
            assert!(m.vm.writable(address, 1).is_err());
            assert!(!m.vm.fault_primary(address, error));
        }
        assert_eq!(traffic.reads(), after);
    }
    assert_eq!(traffic.clusters(), (2, 32, 16));
    assert_eq!(traffic.readonly(), (16, 1));

    let origin = 75_679_744u64;
    let boundary = (origin + (96 << 20)).next_multiple_of(256 << 10) - origin;
    let page = base + crate::memory::down(boundary);
    let prev = traffic.reads();
    assert!(m.vm.fault_primary(page, 20));
    assert_eq!(traffic.reads().0, prev.0 + 2);
    assert!(!m.vm.executable_at(page - PAGE));
    assert!(!m.vm.executable_at(page + PAGE));
    assert_eq!(traffic.clusters(), (2, 32, 16));
    let after = traffic.reads();
    assert!(m.vm.fault_primary(page - PAGE, 20));
    assert!(m.vm.fault_primary(page + PAGE, 20));
    assert_eq!(traffic.reads(), after);
    assert_eq!(traffic.clusters(), (4, 47, 16));
    assert_eq!(traffic.primary().0, 50);
    assert_eq!(traffic.paging()[0] + 1, traffic.reads().0);
    std::println!(
        "cluster={:?} primary={:?} readonly={:?} paging={:?}",
        traffic.clusters(),
        traffic.primary(),
        traffic.readonly(),
        traffic.paging()
    );
}

#[cfg(feature = "demand-reuse")]
#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn reuse_after_child_exec_requires_no_reread_even_after_window_eviction() {
    let launch = finish(
        LibraryLaunch::open_cluster(fs::File::open(medium()).unwrap()).unwrap(),
        (203, 52_965_888),
    );
    let traffic = launch.traffic();
    let mut fs = launch.test_mount().unwrap();
    let mut m = Machine::new(&mut fs, false);
    let mut regs = m.load(&[COMMAND.into()], &[]).unwrap();
    let p = m.vm.allocate(PAGE, PAGE, 3).unwrap();
    m.vm.write(p, b"/proc/self/exe\0").unwrap();
    let base = m.vm.primary_base();
    let skew = base % (16 * PAGE);
    let text = (32 << 20) - skew;
    let data = (192 << 20) - skew;
    assert!(m.vm.fault_primary(base + text, 20));
    assert!(m.vm.fault_primary(base + data, 4));
    let expected = m.vm.read(base + text, 8).unwrap();
    let child = m.fork_process(&regs, [17, 0, 0, 0, 0, 0]).unwrap();
    regs.rax = child;
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.family.pid(), child);
    assert_eq!(m.execve(&mut regs, p, 0, 0), Ok(0));
    let active = m.vm.primary_base();
    let file = m.fs.primary_plan(COMMAND).unwrap().unwrap().file.clone();
    // Rotate past the entire 256-block window before using either page.
    for index in 0..260 {
        file.read((80 << 20) + index * (256 << 10), 1).unwrap();
    }
    let before = traffic.reads();
    assert!(m.vm.fault_primary_from(active + text, 20, m.family.parked_memory()));
    assert!(
        !m.vm
            .fault_primary_from(active + data, 20, m.family.parked_memory())
    );
    assert!(m.vm.fault_primary_from(active + data, 4, m.family.parked_memory()));
    assert_eq!(traffic.reads(), before);
    assert_eq!(traffic.reuse(), (2, 32));
    assert_eq!(traffic.clusters(), (4, 64, 16));
    assert!(m.vm.executable_at(active + text));
    assert!(!m.vm.executable_at(active + data));
    assert!(m.vm.write(active + data, b"X").is_err());
    assert_eq!(m.vm.read(active + text, 8).unwrap(), expected);
    m.vm.protect(active + text, PAGE, 3).unwrap();
    m.vm.write(active + text, &[expected[0] ^ 0xff]).unwrap();
    m.exit = Some(0);
    m.rotate(&mut regs, false).unwrap();
    assert_eq!(m.family.pid(), 1);
    assert_eq!(m.vm.read(base + text, 8).unwrap(), expected);
    assert_eq!(traffic.reads(), before);
    std::println!(
        "reuse={:?} before={before:?} after={:?}",
        traffic.reuse(),
        traffic.reads()
    );
}

#[cfg(feature = "demand-window512")]
#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn window512_keeps_only_requested_blocks_until_the_first_accepted_frame() {
    let launch = finish(
        LibraryLaunch::open_window512(fs::File::open(medium()).unwrap()).unwrap(),
        (203, 52_965_888),
    );
    let traffic = launch.traffic();
    let mut fs = launch.test_mount().unwrap();
    let mut m = Machine::new(&mut fs, false);
    m.load(&[COMMAND.into()], &[]).unwrap();
    assert_eq!(traffic.reads(), (204, 53_228_544));
    let (live, peak, returned, _) = traffic.window();
    assert!(live <= 204 && live == peak && returned == 0);
    let file = m.fs.primary_plan(COMMAND).unwrap().unwrap().file.clone();
    let scan = || {
        for i in 0..384 {
            let offset = (16 << 20) + i * (256 << 10);
            assert_eq!(file.read(offset, 1).unwrap().len(), 1);
        }
    };
    scan();
    let cold = traffic.reads();
    let (live, peak, returned, _) = traffic.window();
    assert_eq!((live, peak, returned), (512, 512, 0));
    scan();
    assert_eq!(traffic.reads(), cold);
    let owner = m.fs.pending.owner.as_ref().unwrap();
    assert!(owner.finish_window());
    let (live, peak, returned, _) = traffic.window();
    assert_eq!((live, peak, returned), (256, 512, 256));
    assert_eq!(traffic.reads(), cold);
    assert!(owner.finish_window());
    assert_eq!(traffic.window().2, 256);
    scan();
    assert_eq!(traffic.reads().0, cold.0 + 384);
    assert_eq!(traffic.window().0, 256);
    std::println!(
        "window512={:?} first_scan={cold:?} second_scan={cold:?} after_trim={:?} paging={:?}",
        traffic.window(),
        traffic.reads(),
        traffic.paging()
    );
}

#[cfg(feature = "demand-window512")]
#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn window512_checks_the_original_digest_on_a_late_failed_transfer() {
    let count = Arc::new(AtomicUsize::new(0));
    let launch = finish(
        LibraryLaunch::open_window512(Fault {
            file: fs::File::open(medium()).unwrap(),
            count: count.clone(),
        })
        .unwrap(),
        (203, 52_965_888),
    );
    let traffic = launch.traffic();
    let fs = launch.test_mount().unwrap();
    let file = fs.primary_plan(COMMAND).unwrap().unwrap().file.clone();
    for i in 0..160 {
        file.read((16 << 20) + i * (256 << 10), 1).unwrap();
    }
    assert!(traffic.window().0 > 256);
    count.store(1, Ordering::Relaxed);
    assert_eq!(file.read(80 << 20, 1), Err(5));
    let failed = traffic.reads();
    assert_eq!(file.read(16 << 20, 1), Err(5));
    assert_eq!(traffic.reads(), failed);
    assert!(fs.pending.failed());
}

#[cfg(all(feature = "demand-stack", not(feature = "parallel-quantum")))]
#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn telegram_stack_misses_never_read_the_medium_or_change_primary_rights() {
    use crate::kernel::PrimaryFault;
    let launch = read_data();
    let traffic = launch.traffic();
    let mut fs = launch.test_mount().unwrap();
    let mut m = Machine::new(&mut fs, false);
    let regs = m.load(&[COMMAND.into()], &[]).unwrap();
    let ranges = m.vm.fault_ranges().unwrap();
    let text = ranges.image.unwrap();
    let stack = ranges.stack.unwrap();
    assert!(text.end <= stack.start || stack.end <= text.start);
    assert_eq!(stack.end - stack.start, crate::stack::SIZE - 16 * PAGE);
    assert!(stack.end <= regs.rsp && regs.rsp < stack.end + 16 * PAGE);
    let address = stack.end - PAGE - 1;
    let before = traffic.reads();
    assert_eq!(m.primary_fault(address, 20), PrimaryFault::Failed);
    assert_eq!(m.primary_fault(address, 6), PrimaryFault::Resolved);
    assert_eq!(m.vm.read(address, 8).unwrap(), [0; 8]);
    m.vm.write(address, b"private").unwrap();
    assert_eq!(m.vm.read(address, 7).unwrap(), b"private");
    assert!(!m.vm.executable_at(address));
    assert_eq!(m.vm.primary_range(), Some(text.clone()));
    assert!(m.vm.write(text.start, b"x").is_err());
    assert_eq!(traffic.reads(), before);
    std::println!("stack deferred_bytes={} initial_bytes={} reads={before:?}",
        stack.end - stack.start, crate::stack::SIZE - (stack.end - stack.start));
}

#[cfg(feature = "demand-block")]
#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn whole_digest_installs_only_complete_same_rights_pages_without_read_ahead() {
    use crate::context::MAP_CHUNK;
    let launch = finish(
        LibraryLaunch::open_block(fs::File::open(medium()).unwrap()).unwrap(),
        (203, 52_965_888),
    );
    let traffic = launch.traffic();
    let mut fs = launch.test_mount().unwrap();
    let mut m = Machine::new(&mut fs, false);
    let mut regs = m.load(&[COMMAND.into()], &[]).unwrap();
    assert_eq!(traffic.reads(), (204, 53_228_544));
    let base = m.vm.primary_base();
    let file = m.fs.primary_plan(COMMAND).unwrap().unwrap().file.clone();
    let origin = 75_679_744u64;
    let block = 256u64 << 10;
    let mut chosen = Vec::new();
    for (offset, error) in [(64u64 << 20, 20), (192u64 << 20, 4)] {
        // Pick an actual complete span which is not divided by a PT.
        let mut lo = ((origin + offset).next_multiple_of(block) - origin).next_multiple_of(PAGE);
        while (base + lo) % MAP_CHUNK + 63 * PAGE > MAP_CHUNK {
            lo += block;
        }
        chosen.push((lo, error));
        let before = traffic.reads();
        let n = 63 * PAGE;
        let joined = lo + n;
        let at = base + lo;
        let mut called = false;
        // Adding one crossing page is not allowed to fetch a second block.
        assert!(file.visit_primary(lo as usize..(joined + PAGE) as usize, &mut |_| {
            called = true;
            Ok(64)
        }).is_err());
        assert!(!called);
        assert_eq!(traffic.reads(), before);
        if error == 4 {
            assert!(!m.vm.fault_primary(at, 20));
            assert_eq!(traffic.reads(), before);
        }
        assert!(m.vm.fault_primary(at + 37 * PAGE + 3, error));
        assert_eq!(traffic.reads(), (before.0 + 1, before.1 + 262_656));
        let after = traffic.reads();
        let expected = file.read(lo as usize, n as usize).unwrap();
        assert_eq!(m.vm.read(at, n as usize).unwrap(), expected);
        for p in 0..63 {
            let addr = at + p * PAGE;
            assert_eq!(m.vm.executable_at(addr), error == 20);
            assert!(m.vm.writable(addr, 1).is_err());
            assert!(!m.vm.fault_primary(addr, error));
        }
        assert_eq!(traffic.reads(), after);
        assert!(!m.vm.executable_at(at - PAGE));
        assert!(!m.vm.executable_at(at + n));
    }
    assert_eq!(traffic.clusters(), (2, 126, 63));
    assert_eq!(traffic.borrowed(), (2, 126, 0));
    assert_eq!(traffic.readonly(), (63, 1));

    // A crossing page still needs two verified blocks and no neighbours.
    let boundary = (origin + (96 << 20)).next_multiple_of(block) - origin;
    let cross = base + crate::memory::down(boundary);
    let before = traffic.reads();
    assert!(m.vm.fault_primary(cross, 20));
    assert_eq!(traffic.reads().0, before.0 + 2);
    assert_eq!(traffic.borrowed(), (2, 126, 1));
    let after = traffic.reads();
    assert!(m.vm.fault_primary(cross - PAGE, 20));
    assert!(m.vm.fault_primary(cross + PAGE, 20));
    assert_eq!(traffic.reads(), after);

    // On a second exec neither the original PT nor the destination PT
    // may be crossed even if the two bases are differently aligned.
    let path = m.vm.allocate(PAGE, PAGE, 3).unwrap();
    m.vm.write(path, b"/proc/self/exe\0").unwrap();
    regs.rax = m.fork_process(&regs, [17, 0, 0, 0, 0, 0]).unwrap();
    m.rotate(&mut regs, false).unwrap();
    m.execve(&mut regs, path, 0, 0).unwrap();
    let active = m.vm.primary_base();
    let before = traffic.reads();
    for (lo, rights) in chosen {
        let at = active + lo;
        assert!(m.vm.fault_primary_from(at, rights, m.family.parked_memory()));
        if at % MAP_CHUNK + 63 * PAGE > MAP_CHUNK {
            assert!(m.vm.fault_primary_from(at + 62 * PAGE, rights, m.family.parked_memory()));
        }
        assert_eq!(m.vm.executable_at(at), rights == 20);
        assert!(m.vm.write(at, b"!").is_err());
    }
    assert_eq!(traffic.reuse().1, 126);
    assert_eq!(traffic.reads(), before);
    std::println!("digest={:?} borrowed={:?} reuse={:?} reads={before:?}",
                  traffic.clusters(), traffic.borrowed(), traffic.reuse());
}

#[cfg(feature = "demand-block")]
#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn whole_digest_refuses_every_leaf_on_corruption_outside_the_faulting_page() {
    let fault = Arc::new(AtomicUsize::new(0));
    let launch = finish(
        LibraryLaunch::open_block(Fault {
            file: fs::File::open(medium()).unwrap(),
            count: fault.clone(),
        }).unwrap(),
        (203, 52_965_888),
    );
    let traffic = launch.traffic();
    let mut fs = launch.test_mount().unwrap();
    let mut m = Machine::new(&mut fs, false);
    m.load(&[COMMAND.into()], &[]).unwrap();
    let origin = 75_679_744u64;
    let first = ((origin + (64 << 20)).next_multiple_of(256 << 10) - origin).next_multiple_of(PAGE);
    let at = m.vm.primary_base() + first;
    let before = traffic.reads();
    // The source flips a byte near the middle of the next device request.
    // The fault targets the very first page. Checking only that page fails this test.
    fault.store(1, Ordering::Relaxed);
    assert!(!m.vm.fault_primary(at, 20));
    assert!(m.fs.pending.failed());
    for n in 0..63 {
        assert!(!m.vm.executable_at(at + n * PAGE));
        assert!(!m.vm.fault_primary(at + n * PAGE, 20));
    }
    assert_eq!(traffic.reads().0, before.0 + 1);
    assert_eq!(traffic.primary().0, 2);
    assert_eq!(traffic.borrowed(), (0, 0, 0));
}

#[cfg(feature = "demand-block")]
#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn whole_digest_reduces_faults_for_the_same_dense_trace_and_same_disk_requests() {
    let mut reference = None;
    for wide in [false, true] {
        let disk = fs::File::open(medium()).unwrap();
        let source = if wide {
            LibraryLaunch::open_block(disk)
        } else {
            LibraryLaunch::open_window512(disk)
        };
        let launch = finish(source.unwrap(), (203, 52_965_888));
        let traffic = launch.traffic();
        let mut fs = launch.test_mount().unwrap();
        let mut m = Machine::new(&mut fs, false);
        m.load(&[COMMAND.into()], &[]).unwrap();
        let base = m.vm.primary_base();
        let file = m.fs.primary_plan(COMMAND).unwrap().unwrap().file.clone();
        let mut visited = 0;
        let mut faults = 0;
        let origin = 75_679_744u64;
        // A controlled dense trace, not an estimate of actual application locality.
        for (offset, error) in [(64u64 << 20, 20), (192u64 << 20, 4)] {
            for index in 0..8 {
                let boundary = (origin + offset).next_multiple_of(256 << 10) - origin;
                let start = boundary.next_multiple_of(PAGE) + index * (512 << 10);
                let at = base + start;
                for n in 0..63 {
                    if m.vm.fault_primary(at + n * PAGE, error) {
                        faults += 1;
                    }
                    visited += 1;
                }
                assert_eq!(traffic.primary().0, 2 + visited);
                let size = (63 * PAGE) as usize;
                assert_eq!(m.vm.read(at, size).unwrap(), file.read(start as usize, size).unwrap());
            }
        }
        assert_eq!(traffic.reads(), (220, 53_228_544 + 16 * 262_656));
        let (pages, reads, fetches, bytes) = traffic.primary();
        assert_eq!(pages, 2 + 1008);
        assert_eq!(faults, reads + fetches);
        std::println!("wide={wide} pages={visited} faults={faults} traffic={:?}", traffic.reads());
        if let Some((narrow, charged)) = reference {
            assert_eq!(bytes, charged);
            assert!(faults * 2 <= narrow);
        } else {
            reference = Some((faults, bytes));
        }
    }
}
