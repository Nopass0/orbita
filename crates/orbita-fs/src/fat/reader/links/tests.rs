//! Sparse FAT32 partition image. Keep the BPB, both tables and directories
//! in memory, generating distinct data sectors from their physical LBAs.
use super::super::FileCursor;
use super::*;
use crate::fat::{
    FatDirEntry,
    frozen::{FatReadMount, MediaEpoch, ReadPartition},
};
use crate::{BlockDeviceError, FsError};
use alloc::{sync::Arc, vec};
use spin::Mutex;

#[cfg(feature = "protected-read-pair")]
mod paired;

const SECTORS: u32 = 917_504;
const FAT: u32 = 32;
const STRIDE: u32 = 896;
const DATA: u32 = FAT + 2 * STRIDE;
const FIRST: u32 = 7;
const FILE: u32 = DATA + (FIRST - 2) * 8;
const BYTES: u32 = 8 * SECTOR as u32;
const PATH: &str = "/SYSTEM/DESKTOP.TAR";
const SMALL: u32 = BYTES * 513 - 11;
type Log = Arc<Mutex<Vec<(u32, u32)>>>;

enum Fault {
    None,
    Io,
    Swap,
}

struct Image {
    header: Vec<u8>,
    entry: FatDirEntry,
    epoch: Arc<MediaEpoch>,
    reads: Log,
    fault: Fault,
}

impl Image {
    fn new(size: u32) -> Self {
        let mut header = vec![0; FILE as usize * SECTOR];
        header[11..13].copy_from_slice(&512u16.to_le_bytes());
        header[13] = 8;
        header[14] = FAT as u8;
        header[16] = 2;
        header[32..36].copy_from_slice(&SECTORS.to_le_bytes());
        header[36..40].copy_from_slice(&STRIDE.to_le_bytes());
        header[44] = 2;
        header[510..512].copy_from_slice(&[0x55, 0xaa]);
        let root = &mut header[(DATA as usize * SECTOR)..];
        root[..11].copy_from_slice(b"SYSTEM     ");
        root[11] = 0x10;
        root[26] = 3;
        let dir = &mut root[BYTES as usize..];
        dir[..11].copy_from_slice(b"DESKTOP TAR");
        dir[11] = 0x20;
        dir[26] = FIRST as u8;
        dir[28..32].copy_from_slice(&size.to_le_bytes());
        let mut image = Self {
            header,
            fault: Fault::None,
            reads: Arc::default(),
            epoch: MediaEpoch::new(SECTORS),
            entry: FatDirEntry {
                name: "DESKTOP.TAR".into(),
                is_dir: false,
                first_cluster: FIRST,
                size,
            },
        };
        for c in 0..=3 {
            image.link(c, u32::MAX);
        }
        let last = FIRST + size.div_ceil(BYTES) - 1;
        for c in FIRST..last {
            image.link(c, c + 1);
        }
        image.link(last, u32::MAX);
        image
    }

    fn link(&mut self, from: u32, to: u32) {
        for table in [FAT, FAT + STRIDE] {
            let at = table as usize * SECTOR + from as usize * 4;
            self.header[at..at + 4].copy_from_slice(&(to | 0xf000_0000).to_le_bytes());
        }
    }

    fn mount(self) -> (FatReadMount<Self>, FatDirEntry, Log) {
        let entry = self.entry.clone();
        let reads = self.reads.clone();
        (FatReadMount::new(self).unwrap(), entry, reads)
    }
}

impl ReadPartition for Image {
    fn current(&self) -> Option<&Arc<MediaEpoch>> {
        Some(&self.epoch)
    }

    fn read(&mut self, lba: u32, out: &mut [u8]) -> bool {
        let count = (out.len() / SECTOR) as u32;
        assert!((1..=128).contains(&count) && lba + count <= SECTORS);
        self.reads.lock().push((lba, count));
        if lba < FILE {
            let at = lba as usize * SECTOR;
            out.copy_from_slice(&self.header[at..at + out.len()]);
            if lba < DATA && count > 1 {
                match self.fault {
                    Fault::Io => return false,
                    Fault::Swap => self.epoch = MediaEpoch::new(SECTORS),
                    Fault::None => (),
                }
            }
        } else {
            for (n, block) in out.as_chunks_mut::<SECTOR>().0.iter_mut().enumerate() {
                block.fill(((lba + n as u32) % 251) as u8);
            }
        }
        true
    }

    fn read_with_work(&mut self, lba: u32, out: &mut [u8], work: &mut dyn FnMut()) -> bool {
        work();
        self.read(lba, out)
    }
}

fn read(mount: &FatReadMount<Image>, entry: &FatDirEntry, batch: bool) -> Result<Vec<u8>, FsError> {
    let mut observed = Vec::with_capacity(entry.size as usize);
    let visit = |fat: &mut FatVolume<'_>| {
        fat.read_file_matching_observed(PATH, entry, &mut |bytes, _| {
            observed.extend_from_slice(bytes)
        })
        .map_err(|_| FsError::Corrupted)
    };
    let output = if batch {
        mount.with_archive_links(visit)?
    } else {
        mount.with_volume(visit)?
    };
    assert_eq!(entry.size as usize, output.len());
    assert!(output == observed);
    Ok(output)
}

fn table(reads: &Log) -> Vec<(u32, u32)> {
    reads
        .lock()
        .iter()
        .copied()
        .filter(|&(lba, _)| (FAT..DATA).contains(&lba))
        .collect()
}

fn payload(reads: &Log) -> Vec<(u32, u32)> {
    reads
        .lock()
        .iter()
        .copied()
        .filter(|&(lba, _)| lba >= FILE)
        .collect()
}

#[test]
fn full_archive_combines_98_misses_without_extra_sectors_or_changed_payload() {
    let (control, entry, a) = Image::new(51_363_840).mount();
    let (trial, _, b) = Image::new(entry.size).mount();
    let normal = read(&control, &entry, false).unwrap();
    assert!(normal == read(&trial, &entry, true).unwrap());
    assert_eq!(
        table(&a),
        (FAT..FAT + 99).map(|lba| (lba, 1)).collect::<Vec<_>>()
    );
    assert_eq!(table(&b), [(FAT, 1), (FAT + 1, 98)]);
    assert_eq!(payload(&a).len(), 784);
    assert_eq!(payload(&a), payload(&b));
}

#[test]
fn fragmented_active_second_fat_uses_real_addresses_and_unpadded_observer() {
    let image = || {
        let mut disk = Image::new(SMALL);
        disk.link(139, 60_000);
        disk.link(60_000, 141);
        disk.header[40] = 0x81;
        disk.header[FAT as usize * SECTOR..(FAT + STRIDE) as usize * SECTOR].fill(0);
        disk.mount()
    };
    let (control, entry, a) = image();
    let (trial, _, b) = image();
    let normal = read(&control, &entry, false).unwrap();
    let output = read(&trial, &entry, true).unwrap();
    assert!(normal == output);
    assert_eq!(payload(&a), payload(&b));
    let jump = DATA + (60_000 - 2) * 8;
    assert!(payload(&b).contains(&(jump, 8)));
    assert_eq!(output[((140 - FIRST) * BYTES) as usize], (jump % 251) as u8);
    assert!(
        table(&b)
            .iter()
            .all(|&(lba, n)| lba >= FAT + STRIDE && lba + n <= DATA)
    );
    assert_eq!(table(&b)[1], (FAT + STRIDE + 1, 4));
}

#[test]
fn failure_or_epoch_change_during_link_read_retires_mount_without_retry() {
    for fault in [Fault::Io, Fault::Swap] {
        let mut disk = Image::new(SMALL);
        disk.fault = fault;
        let (mount, entry, reads) = disk.mount();
        assert!(matches!(
            read(&mount, &entry, true),
            Err(FsError::Device(BlockDeviceError::IoError))
        ));
        assert!(!mount.is_live());
        assert_eq!(
            mount.with_archive_links(|_| Ok(())),
            Err(FsError::InvalidHandle)
        );
        assert_eq!(reads.lock().last(), Some(&(FAT + 1, 4)));
        assert_eq!(table(&reads), [(FAT, 1), (FAT + 1, 4)]);
    }
}

#[test]
fn refusal_before_io_uses_the_ordinary_link_and_observer_path() {
    let (mount, entry, log) = Image::new(SMALL).mount();
    let normal = read(&mount, &entry, false).unwrap();
    let expected = core::mem::take(&mut *log.lock());
    let mut observed = Vec::new();
    let bytes = mount
        .with_archive_links(|fat| {
            let found = fat.find_file(PATH, Some(&entry)).unwrap();
            let mut cursor = FileCursor::new(fat, found, Mode::Observed).unwrap();
            let mut attempted = false;
            cursor.links = Window::reserve(fat, &Mode::Observed, FIRST, 513, |buffer, n| {
                attempted = true;
                assert_eq!(n, 4 * SECTOR);
                buffer.try_reserve_exact(usize::MAX)
            });
            assert!(attempted && cursor.links.is_none());
            assert!(
                cursor
                    .advance(
                        fat,
                        usize::MAX,
                        Some(&mut |b, _| observed.extend_from_slice(b))
                    )
                    .unwrap()
            );
            Ok(cursor.out)
        })
        .unwrap();
    assert!(bytes == normal && observed == normal);
    assert_eq!(*log.lock(), expected);
    assert!(mount.is_live());
}

#[test]
fn invalid_batched_links_and_changed_directory_binding_are_rejected() {
    for value in [0, 0x0fff_fff7, 0x0fff_ffff, 134] {
        let mut disk = Image::new(SMALL);
        disk.link(139, value);
        let (mount, mut entry, log) = disk.mount();
        entry.size -= 1;
        assert!(read(&mount, &entry, true).is_err());
        assert!(payload(&log).is_empty());
        assert_eq!(table(&log), [(FAT, 1)]);
        entry.size += 1;
        assert!(read(&mount, &entry, true).is_err());
        assert_eq!(table(&log).last(), Some(&(FAT + 1, 4)));
    }
}

#[test]
fn window_stays_inside_valid_entries_and_transport_bounds_on_other_layouts() {
    let (mount, _, log) = Image::new(SMALL).mount();
    mount
        .with_archive_links(|fat| {
            let reserve = |mode, first, count| {
                Window::reserve(fat, mode, first, count, Vec::try_reserve_exact)
            };
            let last = fat.media.total_clusters + 1;
            assert!(reserve(&Mode::Plain, FIRST, 1000).is_none());
            assert!(reserve(&Mode::Checked, FIRST, 1000).is_none());
            assert!(reserve(&Mode::Observed, FIRST, 1).is_none());
            assert!(reserve(&Mode::Observed, last, 1000).is_none());
            let window = reserve(&Mode::Observed, last - 300, 5000).unwrap();
            assert_eq!(
                window.lba + window.sectors as u64,
                u64::from(FAT + last / 128 + 1)
            );
            let window = reserve(&Mode::Observed, FIRST, 50000).unwrap();
            assert_eq!(window.sectors, 128);
            Ok(())
        })
        .unwrap();
    assert_eq!(*log.lock(), [(0, 1)]);
}
