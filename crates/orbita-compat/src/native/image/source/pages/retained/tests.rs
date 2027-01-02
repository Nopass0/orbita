use super::*;
use alloc::{boxed::Box, vec};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};
use sha2::{Digest, Sha256};

#[cfg(feature = "source-shared-block")]
mod shared;

const SIZE: usize = 2 * GROUP + PAGE + 193;

struct Disk {
    length: AtomicUsize,
    checks: AtomicUsize,
    retire_on: AtomicUsize,
    calls: AtomicUsize,
    corrupt: AtomicBool,
    short: AtomicBool,
    #[cfg(feature = "source-verified-pair")]
    decline: AtomicBool,
}

fn value(i: usize) -> u8 {
    (i % 251) as u8
}

impl FileSource for Disk {
    fn load(&self) -> Result<Arc<Vec<u8>>, FsError> {
        panic!("no full reads")
    }

    fn range_len(&self) -> Option<usize> {
        Some(self.length.load(SeqCst))
    }

    fn range_failed(&self) -> bool {
        self.checks.fetch_add(1, SeqCst) + 1 == self.retire_on.load(SeqCst)
    }

    fn range_usage(&self) -> Option<(u64, u64)> {
        Some((0, self.calls.load(SeqCst) as u64))
    }

    fn read_at(&self, at: usize, out: &mut [u8]) -> Result<usize, FsError> {
        assert!(at.is_multiple_of(PAGE));
        assert!(!out.is_empty());
        assert!(out.len().is_multiple_of(PAGE) || at + out.len() == SIZE);
        self.calls.fetch_add(1, SeqCst);
        for (i, b) in out.iter_mut().enumerate() {
            *b = value(at + i);
        }
        if self.corrupt.load(SeqCst) {
            out[0] ^= 1;
        }
        Ok(out.len() - usize::from(self.short.load(SeqCst)))
    }

    #[cfg(feature = "source-verified-pair")]
    fn try_read_pair_at(&self, at: usize, out: &mut [u8]) -> Result<Option<usize>, FsError> {
        if self.decline.load(SeqCst) {
            return Ok(None);
        }
        assert_eq!(out.len(), 2 * GROUP);
        self.read_at(at, out).map(Some)
    }
}

fn fixture() -> (Arc<Disk>, File) {
    let disk = Arc::new(Disk {
        length: AtomicUsize::new(SIZE),
        checks: AtomicUsize::new(0),
        retire_on: AtomicUsize::new(0),
        calls: AtomicUsize::new(0),
        corrupt: AtomicBool::new(false),
        short: AtomicBool::new(false),
        #[cfg(feature = "source-verified-pair")]
        decline: AtomicBool::new(false),
    });
    let mut table = Vec::new();
    for page in (0..SIZE).map(value).collect::<Vec<_>>().chunks(PAGE) {
        table.extend_from_slice(&Sha256::digest(page));
    }
    let source = Verified::new(disk.clone(), Box::leak(table.into_boxed_slice()), SIZE).unwrap();
    (disk, File::new(source, || usize::MAX))
}

#[test]
fn only_requested_verified_bytes_can_be_reused_across_a_seam() {
    let (disk, file) = fixture();
    let mut data = vec![0; GROUP];
    assert_eq!(file.range_usage(), Some((0, 0)));
    assert_eq!(file.read_at(GROUP, &mut data), Ok(GROUP));
    assert_eq!(file.read_at(0, &mut data), Ok(GROUP));
    data.fill(55);
    assert_eq!(file.read_at(GROUP - 2, &mut data), Ok(GROUP));
    assert!(
        data.iter()
            .enumerate()
            .all(|(i, &b)| b == value(GROUP - 2 + i))
    );
    assert_eq!(disk.calls.load(SeqCst), 2);
    assert_eq!(file.range_usage(), Some((0, 2)));
    let mut tail = vec![0; PAGE + 193];
    assert_eq!(file.read_at(2 * GROUP, &mut tail), Ok(PAGE + 193));
    assert_eq!(disk.calls.load(SeqCst), 3);
    assert_eq!(file.read_at(SIZE - 9, &mut tail[..9]), Ok(9));
    assert_eq!(disk.calls.load(SeqCst), 3);
    assert_eq!(file.cache.lock().used, SIZE);
    assert!(file.read_at(0, &mut vec![0x55; GROUP + 1]).is_err());
    assert!(file.read_at(usize::MAX, &mut tail[..9]).is_err());
    assert_eq!(file.read_at(SIZE, &mut []), Ok(0));
    assert!(!file.range_failed());
}

#[test]
fn a_partial_hit_cannot_expose_anything_after_a_bad_miss() {
    for short in [false, true] {
        let (disk, file) = fixture();
        let mut data = vec![0; GROUP];
        assert_eq!(file.read_at(0, &mut data), Ok(GROUP));
        disk.corrupt.store(!short, SeqCst);
        disk.short.store(short, SeqCst);
        assert!(file.read_at(PAGE, &mut data).is_err());
        assert!(data.iter().all(|b| *b == 0));
        assert!(file.range_failed());
        assert_eq!(file.cache.lock().used, 0);
        disk.corrupt.store(false, SeqCst);
        disk.short.store(false, SeqCst);
        assert!(file.read_at(0, &mut data).is_err());
        assert_eq!(disk.calls.load(SeqCst), 2);
    }
}

#[test]
fn revocation_before_or_during_a_hit_is_permanent_even_if_the_source_recovers() {
    for point in [0, 1, 2] {
        let (disk, file) = fixture();
        let mut bytes = vec![0; GROUP];
        assert_eq!(file.read_at(0, &mut bytes), Ok(GROUP));
        if point == 0 {
            disk.length.store(SIZE + 1, SeqCst);
        } else {
            disk.retire_on
                .store(disk.checks.load(SeqCst) + point, SeqCst);
        }
        assert_eq!(file.read_at(0, &mut bytes), Err(FsError::InvalidHandle));
        assert!(bytes.iter().all(|b| *b == 0));
        disk.length.store(SIZE, SeqCst);
        assert!(file.range_failed());
        assert_eq!(file.cache.lock().used, 0);
        assert_eq!(file.read_at(0, &mut bytes), Err(FsError::InvalidHandle));
        assert_eq!(disk.calls.load(SeqCst), 1);
    }
}

#[cfg(feature = "source-verified-meter")]
#[test]
fn pressure_and_expiry_between_launches_survive_the_device_timer_reset() {
    let (_, mut file) = fixture();
    let meter = Box::leak(Box::new(super::super::Meter::new(|| 100)));
    file.source = file.source.metered(meter);
    let mut data = vec![0; PAGE];
    let bytes = PAGE as u64;
    file.free = || HEADROOM;
    assert_eq!(file.read_at(0, &mut data), Ok(PAGE));
    file.free = || usize::MAX;
    assert_eq!(file.read_at(0, &mut data), Ok(PAGE));
    assert_eq!(file.read_at(0, &mut data[..13]), Ok(13));
    assert_eq!(meter.drain_retained(), [13, bytes, bytes, 0, 0]);
    file.collect(1);
    file.collect(GRACE_MS + 1);
    // Idle release precedes creation of the next process.
    assert_eq!(meter.drain(), [2, 2 * bytes, 0, 0]);
    assert_eq!(file.read_at(0, &mut data), Ok(PAGE));
    assert_eq!(meter.drain_retained(), [0, bytes, 0, 0, bytes]);
    file.free = || HEADROOM - 1;
    file.collect(GRACE_MS + 2);
    file.collect(GRACE_MS + 3);
    assert_eq!(meter.drain_retained(), [0, 0, 0, bytes, 0]);
    assert_eq!(meter.drain_retained(), [0; 5]);
}

#[test]
fn expiry_pressure_and_reversed_time_release_bytes_but_do_not_revoke_the_source() {
    let (disk, mut file) = fixture();
    let mut data = vec![0; GROUP];
    file.free = || HEADROOM;
    assert_eq!(file.read_at(0, &mut data), Ok(GROUP));
    assert_eq!(file.cache.lock().used, 0);
    file.free = || usize::MAX;
    assert_eq!(file.read_at(0, &mut data), Ok(GROUP));
    file.collect(1);
    file.collect(GRACE_MS);
    assert_eq!(file.cache.lock().used, GROUP);
    assert_eq!(file.read_at(0, &mut data), Ok(GROUP));
    file.collect(GRACE_MS + 1);
    assert_eq!(file.cache.lock().used, GROUP);
    file.collect(GRACE_MS * 2 + 1);
    assert_eq!(file.cache.lock().used, 0);
    assert_eq!(file.read_at(0, &mut data), Ok(GROUP));
    file.collect(40);
    file.collect(39);
    assert_eq!(file.cache.lock().used, 0);
    assert_eq!(file.read_at(0, &mut data), Ok(GROUP));
    file.free = || HEADROOM - 1;
    file.collect(41);
    assert_eq!(file.cache.lock().used, 0);
    assert!(!file.range_failed());
    assert_eq!(disk.calls.load(SeqCst), 4);
}

#[test]
fn copies_are_bound_to_one_checked_installation_and_the_receipt_is_weak() {
    let block = BlockSize(PAGE as u32);
    let mut fs = MemoryVolume::new(
        VolumeId(1),
        block,
        4096,
        FsCapabilities {
            block_size: block,
            features: &[],
        },
    );
    fs.create_dir_all("/programs").unwrap();
    let path = "/programs/app";
    let (disk, file) = fixture();
    let root: [u8; 32] = Sha256::digest(file.source.pages).into();
    let receipt = file
        .source
        .install_retained(&mut fs, path, || usize::MAX)
        .unwrap();
    let old = fs.file_source(path).unwrap();
    assert!(receipt.matches(&old, SIZE, &root));
    assert_eq!(disk.calls.load(SeqCst), 0);
    let mut bytes = vec![0; GROUP];
    assert_eq!(old.read_at(0, &mut bytes), Ok(GROUP));
    assert_eq!(old.read_at(0, &mut bytes), Ok(GROUP));
    assert_eq!(disk.calls.load(SeqCst), 1);
    receipt.collect_retained(12);
    receipt.collect_retained(12 + GRACE_MS);
    assert_eq!(old.read_at(0, &mut bytes), Ok(GROUP));
    assert_eq!(disk.calls.load(SeqCst), 2);
    fs.remove_path(path).unwrap();
    let (replacement, next) = fixture();
    let second = next.source.install(&mut fs, path).unwrap();
    let current = fs.file_source(path).unwrap();
    assert!(second.matches(&current, SIZE, &root));
    assert!(!receipt.matches(&current, SIZE, &root));
    assert!(!second.matches(&old, SIZE, &root));
    assert_eq!(current.read_at(0, &mut bytes), Ok(GROUP));
    replacement.corrupt.store(true, SeqCst);
    assert!(current.read_at(0, &mut bytes).is_err());
    assert_eq!(replacement.calls.load(SeqCst), 2);
    assert!(receipt.matches(&old, SIZE, &root));
    drop(old);
    assert!(receipt.retained.as_ref().unwrap().upgrade().is_none());
}

#[cfg(feature = "source-verified-pair")]
#[test]
fn decline_never_populates_and_a_resident_pair_never_counts_as_a_new_command() {
    let (disk, file) = fixture();
    let mut buf = vec![17; 2 * GROUP];
    disk.decline.store(true, SeqCst);
    assert_eq!(file.try_read_pair_at(0, &mut buf), Ok(None));
    assert_eq!(file.cache.lock().used, 0);
    assert!(buf.iter().all(|b| *b == 17));
    disk.decline.store(false, SeqCst);
    assert_eq!(file.try_read_pair_at(0, &mut buf), Ok(Some(2 * GROUP)));
    buf.fill(71);
    assert_eq!(file.try_read_pair_at(0, &mut buf), Ok(None));
    assert!(buf.iter().all(|b| *b == 71));
    assert_eq!(file.read_at(0, &mut buf[..GROUP]), Ok(GROUP));
    assert_eq!(file.read_at(GROUP, &mut buf[GROUP..]), Ok(GROUP));
    assert!(buf.iter().enumerate().all(|(i, &b)| b == value(i)));
    assert_eq!(disk.calls.load(SeqCst), 1);
    disk.retire_on.store(disk.checks.load(SeqCst) + 2, SeqCst);
    assert_eq!(
        file.try_read_pair_at(0, &mut buf),
        Err(FsError::InvalidHandle)
    );
    assert!(buf.iter().all(|b| *b == 0));
    assert_eq!(file.cache.lock().used, 0);
}

#[test]
fn overlapping_inserts_and_budget_exhaustion_do_not_displace_a_verified_copy() {
    let mut cache = Cache {
        used: BUDGET - PAGE * 2,
        ..Cache::default()
    };
    cache.insert(0, &[9; PAGE]);
    cache.insert(PAGE - 1, &[7; PAGE]);
    assert_eq!(cache.used, BUDGET - PAGE);
    cache.insert(PAGE, &[8; PAGE]);
    cache.insert(PAGE * 2, &[7; PAGE]);
    let mut dst = [0; 4];
    assert_eq!(cache.used, BUDGET);
    assert_eq!(cache.spans.len(), 2);
    assert!(cache.copy(PAGE - 2, &mut dst));
    assert_eq!(dst, [9, 9, 8, 8]);
    assert!(!cache.copy(2 * PAGE - 2, &mut dst));
    assert_eq!(dst, [9, 9, 8, 8]);
}

#[test]
fn revoking_the_actual_frozen_mount_invalidates_an_already_resident_page() {
    use orbita_fs::fat::{
        FatDirEntry,
        frozen::{FatReadMount, MediaEpoch, ReadPartition},
    };

    // A one-page FAT16 file behind the same deferred source as the USB loader.
    const SECTORS: u32 = 10_000;
    struct Medium(Arc<MediaEpoch>, Arc<AtomicUsize>);
    impl ReadPartition for Medium {
        fn current(&self) -> Option<&Arc<MediaEpoch>> {
            Some(&self.0)
        }
        fn read(&mut self, lba: u32, dst: &mut [u8]) -> bool {
            dst.fill(0);
            match lba {
                0 => {
                    dst[11..13].copy_from_slice(&512u16.to_le_bytes());
                    dst[13] = 1;
                    dst[14] = 1;
                    dst[16] = 1;
                    dst[17] = 16;
                    dst[22] = 40;
                    dst[32..36].copy_from_slice(&SECTORS.to_le_bytes());
                    dst[510..512].copy_from_slice(&[0x55, 0xaa]);
                }
                1 => {
                    for i in 2..=9u16 {
                        let offset = usize::from(i) * 2;
                        let next = if i == 9 { u16::MAX } else { i + 1 };
                        dst[offset..offset + 2].copy_from_slice(&next.to_le_bytes());
                    }
                }
                2..=40 => {}
                41 => {
                    dst[..11].copy_from_slice(b"APP     BIN");
                    dst[11] = 32;
                    dst[26] = 2;
                    dst[28..32].copy_from_slice(&(PAGE as u32).to_le_bytes());
                }
                42..=49 => {
                    assert!(lba as usize + dst.len() / 512 <= 50);
                    self.1.fetch_add(1, SeqCst);
                    dst.fill(0xA5);
                }
                _ => return false,
            }
            true
        }
    }
    let epoch = MediaEpoch::new(SECTORS);
    let count = Arc::new(AtomicUsize::new(0));
    let mount = FatReadMount::new(Medium(epoch.clone(), count.clone())).unwrap();
    let raw = mount
        .deferred(
            "/APP.BIN",
            &FatDirEntry {
                name: "APP.BIN".into(),
                is_dir: false,
                first_cluster: 2,
                size: PAGE as u32,
            },
        )
        .unwrap();
    let digest = Box::leak(Box::new(<[u8; 32]>::from(Sha256::digest([0xA5; PAGE]))));
    let file = File::new(Verified::new(Arc::new(raw), digest, PAGE).unwrap(), || {
        usize::MAX
    });
    let mut dst = [0; PAGE];
    assert_eq!(count.load(SeqCst), 0);
    assert_eq!(file.read_at(0, &mut dst), Ok(PAGE));
    assert_eq!(dst, [0xA5; PAGE]);
    let first = count.load(SeqCst);
    assert!(first > 0);
    dst.fill(0);
    assert_eq!(file.read_at(0, &mut dst), Ok(PAGE));
    assert_eq!(dst, [0xA5; PAGE]);
    assert_eq!(count.load(SeqCst), first);
    epoch.retire();
    assert_eq!(file.read_at(0, &mut dst), Err(FsError::InvalidHandle));
    assert_eq!(dst, [0; PAGE]);
    assert_eq!(count.load(SeqCst), first);
    assert_eq!(file.cache.lock().used, 0);
    assert!(!mount.is_live());
}
