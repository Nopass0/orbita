use super::*;
use crate::profile::{LibraryLaunch, Telegram, TelegramSectors};
use alloc::sync::Arc;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::fs;

fn medium() -> std::ffi::OsString {
    std::env::var_os("ORBITA_TELEGRAM_READY").unwrap()
}

fn read<R: TelegramSectors + Send + 'static>(disk: R) -> LibraryLaunch<R> {
    let mut source = LibraryLaunch::open(disk).unwrap();
    let traffic = source.traffic();
    let start = traffic.reads();
    assert!(source.icon().is_none());
    let mut last = start;
    let mut steps = 0;
    loop {
        let done = source.step().unwrap();
        let now = traffic.reads();
        assert!(now.0 <= last.0 + 1);
        steps += 1;
        last = now;
        if done {
            break;
        }
    }
    assert_eq!(source.icon().unwrap().len(), 21447);
    assert!(last.1 < Telegram::volume_len().unwrap());
    std::println!("inventory={start:?} loaded={last:?} steps={steps}");
    source
}

#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn genuine_desktop_loader_accepts_the_cold_profile_without_eager_library_reads() {
    let launch = read(fs::File::open(medium()).unwrap());
    let traffic = launch.traffic();
    let prepared = traffic.reads();
    let desktop = launch.launch(None).unwrap();
    std::println!(
        "before_desktop={prepared:?} after_desktop={:?}",
        traffic.reads()
    );
    assert_eq!(traffic.reads(), prepared);
    drop(desktop);
}

#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn every_immutable_library_page_reaches_the_ordinary_memory_backend_from_a_cold_source() {
    let launch = read(fs::File::open(medium()).unwrap());
    let traffic = launch.traffic();
    let mut fs = launch.test_mount().unwrap();
    assert_eq!(fs.pending.files.len(), 386);
    let mut control = Telegram::new(Arc::new(fs::read(medium()).unwrap())).unwrap();
    while !control.check_block().unwrap() {}
    let verified = control.mount().unwrap();
    assert_eq!(fs.dirs, verified.dirs);
    assert_eq!(fs.links, verified.links);
    assert_eq!(
        fs.files.len() + fs.pending.files.len(),
        verified.files.len()
    );
    for (name, data) in &fs.files {
        assert_eq!(data.as_slice(), verified.files[name].as_slice());
    }
    let (mut count, mut regions, mut pages, mut executable) = (0, 0, 0, 0);
    for (name, content) in &verified.files {
        let bytes = content.as_slice();
        if !bytes.starts_with(b"ORBIMG\x04\x01") {
            continue;
        }
        count += 1;
        let mut m = Machine::new(&mut fs, false);
        let buf = m.vm.allocate(PAGE, PAGE, 3).unwrap();
        m.vm.write(buf, name.as_bytes()).unwrap();
        m.vm.write(buf + name.len() as u64, &[0]).unwrap();
        let before = traffic.reads();
        let fd = call(&mut m, 2, [buf, 0, 0, 0, 0, 0]).unwrap();
        assert_eq!(call(&mut m, 5, [fd, buf + 256, 0, 0, 0, 0]), Ok(0));
        assert_eq!(traffic.reads(), before);
        assert_eq!(call(&mut m, 17, [fd, buf + 512, 64, 0, 0, 0]), Ok(64));
        assert_eq!(m.vm.read(buf + 512, 64).unwrap(), &bytes[..64]);
        let rows = u32::from_le_bytes(bytes[16..20].try_into().unwrap());
        for row in bytes[64..].chunks_exact(28).take(rows as usize) {
            let word = |i: usize| u32::from_le_bytes(row[i..i + 4].try_into().unwrap()) as u64;
            let rights = word(4);
            if word(0) != 1 || !matches!(rights, 1 | 5) {
                continue;
            }
            let off = word(8);
            let start = off.next_multiple_of(PAGE);
            let end = (off + word(16)) / PAGE * PAGE;
            if start >= end {
                continue;
            }
            let len = end - start;
            let base = call(&mut m, 9, [0, len, rights, PRIVATE, fd, start]).unwrap();
            assert_eq!(
                m.vm.read(base, len as usize).unwrap(),
                &bytes[start as usize..end as usize]
            );
            assert_eq!(
                call(&mut m, 9, [base, len, rights, PRIVATE | FIXED, fd, start]),
                Ok(base)
            );
            assert!(m.fs.pending.files.contains_key(name));
            for i in (0..len).step_by(PAGE as usize) {
                let at = (start + i) as usize;
                assert_eq!(
                    m.vm.read(base + i, PAGE as usize).unwrap(),
                    &bytes[at..at + PAGE as usize]
                );
                assert_eq!(m.vm.executable_at(base + i), rights == 5);
                assert_eq!(m.vm.write(base + i, b"x"), Err(14));
                pages += 1;
                executable += usize::from(rights == 5);
            }
            regions += 1;
            assert_eq!(call(&mut m, 11, [base, len, 0, 0, 0, 0]), Ok(0));
            assert!(m.vm.read(base, 1).is_err());
        }
        assert_eq!(call(&mut m, 3, [fd, 0, 0, 0, 0, 0]), Ok(0));
    }
    assert_eq!((count, regions, pages, executable), (384, 544, 9718, 5055));
    std::println!(
        "libraries={count} regions={regions} pages={pages} executable={executable} all_read={:?}",
        traffic.reads()
    );
}

#[derive(Clone, Copy)]
enum FaultType {
    Corrupt,
    Short,
    Revoke,
}

struct Fault {
    file: fs::File,
    count: Arc<AtomicUsize>,
    active: Arc<AtomicBool>,
    fault: FaultType,
}

impl TelegramSectors for Fault {
    fn active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    fn file_len(&mut self) -> core::result::Result<u64, &'static str> {
        self.file.file_len()
    }
    fn read_sectors(
        &mut self,
        off: u64,
        dst: &mut [u8],
    ) -> core::result::Result<usize, &'static str> {
        let n = self.file.read_sectors(off, dst)?;
        let count = self.count.load(Ordering::Relaxed);
        if count != 0 && self.count.fetch_sub(1, Ordering::Relaxed) == 1 {
            match self.fault {
                FaultType::Corrupt => dst[n / 2] ^= 1,
                FaultType::Short => return Ok(n - 512),
                FaultType::Revoke => self.active.store(false, Ordering::Relaxed),
            }
        }
        Ok(n)
    }
}

#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn corrupt_first_uncached_library_block_cannot_replace_existing_private_pages() {
    assert_failed_mapping(1, FaultType::Corrupt);
}

#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn corrupt_second_library_block_cannot_publish_the_valid_first_block() {
    assert_failed_mapping(2, FaultType::Corrupt);
}

#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn short_second_transfer_cannot_publish_the_valid_first_block() {
    assert_failed_mapping(2, FaultType::Short);
}

#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn revocation_during_transfer_blocks_even_the_final_verified_bytes() {
    assert_failed_mapping(2, FaultType::Revoke);
}

#[test]
#[ignore = "requires the exact ORBITA_TELEGRAM_READY image"]
fn revoked_inventory_owner_cannot_continue_even_if_reactivated() {
    let active = Arc::new(AtomicBool::new(true));
    let mut launch = LibraryLaunch::open(Fault {
        file: fs::File::open(medium()).unwrap(),
        count: Arc::new(AtomicUsize::new(0)),
        active: active.clone(),
        fault: FaultType::Corrupt,
    })
    .unwrap();
    let before = launch.traffic().reads();
    active.store(false, Ordering::Relaxed);
    assert_eq!(launch.step(), Err("inactive profile owner"));
    active.store(true, Ordering::Relaxed);
    assert_eq!(launch.step(), Err("inactive profile owner"));
    assert_eq!(launch.traffic().reads(), before);
    assert!(launch.icon().is_none());
    assert!(launch.test_mount().is_err());
}

fn assert_failed_mapping(index: usize, fault: FaultType) {
    let count = Arc::new(AtomicUsize::new(0));
    let active = Arc::new(AtomicBool::new(true));
    let launch = read(Fault {
        file: fs::File::open(medium()).unwrap(),
        count: count.clone(),
        active: active.clone(),
        fault,
    });
    let traffic = launch.traffic();
    let mut fs = launch.test_mount().unwrap();
    let mut m = Machine::new(&mut fs, false);
    let name = b"/usr/lib/x86_64-linux-gnu/libgtk-3.so.0.2417.32\0";
    let p = m.vm.allocate(2 * PAGE, PAGE, 3).unwrap();
    m.vm.write(p, name).unwrap();
    let fd = call(&mut m, 2, [p, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!(call(&mut m, 17, [fd, p + PAGE, 736, 0, 0, 0]), Ok(736));
    let rows = m.vm.read(p + PAGE, 736).unwrap();
    let load = rows[64..]
        .chunks_exact(28)
        .find(|r| r[..4] == 1u32.to_le_bytes() && r[4..8] == 5u32.to_le_bytes())
        .unwrap();
    let off = u32::from_le_bytes(load[8..12].try_into().unwrap()) as u64;
    let len = u32::from_le_bytes(load[16..20].try_into().unwrap()) as u64;
    let start = off.next_multiple_of(PAGE) + 2 * (256 << 10);
    let size = 2 * (256 << 10);
    assert!(start + size < off + len);
    let dst = m.vm.allocate(size, PAGE, 3).unwrap();
    m.vm.write(dst, b"keep").unwrap();
    m.vm.write(dst + size - 4, b"last").unwrap();
    let old = traffic.reads();
    count.store(index, Ordering::Relaxed);
    assert_eq!(
        call(&mut m, 9, [dst, size, 5, PRIVATE | FIXED, fd, start]),
        Err(5)
    );
    let issued = old.0 + index as u64;
    assert_eq!(traffic.reads().0, issued);
    assert_eq!(m.vm.read(dst, 4).unwrap(), b"keep");
    assert_eq!(m.vm.read(dst + size - 4, 4).unwrap(), b"last");
    assert!(!m.vm.executable_at(dst));
    assert!(!m.vm.executable_at(dst + size - PAGE));
    assert_eq!(m.vm.write(dst, b"w"), Ok(()));
    assert!(m.fs.pending.failed());
    active.store(true, Ordering::Relaxed);
    assert_eq!(call(&mut m, 17, [fd, p, 1, 0, 0, 0]), Err(5));
    assert_eq!(traffic.reads().0, issued);
    assert_eq!(m.vm.read(p, name.len()).unwrap(), name);
    std::println!("failed_request={issued} no_retries=true old_mapping_intact=true");
}
