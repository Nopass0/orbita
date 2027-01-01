//! Exercise both policies on the same frozen FAT32 connection.
use super::*;
use crate::fat::frozen::{PairedReadPartition, PairedReads};

struct Disk<const QUADS: bool = false> {
    image: Image,
    fail_pair: Fault,
}

impl<const QUADS: bool> ReadPartition for Disk<QUADS> {
    fn current(&self) -> Option<&Arc<MediaEpoch>> {
        self.image.current()
    }

    fn read(&mut self, lba: u32, out: &mut [u8]) -> bool {
        self.image.read(lba, out)
    }

    fn read_with_work(&mut self, lba: u32, out: &mut [u8], work: &mut dyn FnMut()) -> bool {
        self.image.read_with_work(lba, out, work)
    }
}

impl<const QUADS: bool> PairedReadPartition for Disk<QUADS> {
    #[cfg(feature = "protected-read-quad")]
    const ARCHIVE_QUADS: bool = QUADS;

    fn read_pair_with_work(
        &mut self,
        lba: u32,
        out: &mut [u8],
        work: &mut dyn FnMut(),
        live: &dyn Fn(&Arc<MediaEpoch>) -> bool,
    ) -> bool {
        let count = (out.len() / SECTOR) as u32;
        let limit = if QUADS { 512 } else { 256 };
        assert!(lba >= FILE && (129..=limit).contains(&count) && lba + count <= SECTORS);
        assert!(live(&self.image.epoch));
        self.image.reads.lock().push((lba, count));
        for (n, sector) in out.as_chunks_mut::<SECTOR>().0.iter_mut().enumerate() {
            if n == 128 {
                work();
                // The fourth command has already crossed the first link window.
                if lba == FILE + 3 * limit {
                    match self.fail_pair {
                        Fault::Io => return false,
                        Fault::Swap => self.image.epoch = MediaEpoch::new(SECTORS),
                        Fault::None => (),
                    }
                }
                if !live(&self.image.epoch) {
                    return false;
                }
            }
            sector.fill(((lba + n as u32) % 251) as u8);
        }
        live(&self.image.epoch)
    }
}

fn mount(image: Image, fail_pair: Fault) -> (FatReadMount<Disk>, FatDirEntry, Log) {
    let entry = image.entry.clone();
    let reads = image.reads.clone();
    (
        FatReadMount::new(Disk { image, fail_pair }).unwrap(),
        entry,
        reads,
    )
}

#[test]
fn four_policies_deliver_identical_payload_and_keep_metadata_separate() {
    for (pairs, links) in [(false, false), (false, true), (true, false), (true, true)] {
        let (mount, entry, log) = mount(Image::new(51_363_840), Fault::None);
        let mut seen = 0;
        let mut visit = |fat: &mut FatVolume<'_>| {
            fat.read_file_matching_observed(PATH, &entry, &mut |bytes, _| {
                // An observer hashes exactly the original bytes, once and in order.
                assert!(bytes.len().is_multiple_of(SECTOR));
                for block in bytes.chunks_exact(SECTOR) {
                    let lba = FILE + seen / SECTOR as u32;
                    assert_eq!(block, &[(lba % 251) as u8; SECTOR]);
                    seen += SECTOR as u32;
                }
            })
            .map_err(|_| FsError::Corrupted)
        };
        let body = if pairs {
            let (data, count) = if links {
                mount.with_paired_archive_links(&mut visit)
            } else {
                mount.with_paired_volume(&mut visit)
            }
            .unwrap();
            assert_eq!(
                (count.commands, count.pairs, count.sectors),
                (392, 392, 100_320)
            );
            data
        } else if links {
            mount.with_archive_links(&mut visit).unwrap()
        } else {
            mount.with_volume(&mut visit).unwrap()
        };
        assert_eq!(seen, entry.size);
        assert_eq!(body.len(), entry.size as usize);
        let metadata = table(&log);
        if links {
            assert_eq!(metadata, [(FAT, 1), (FAT + 1, 98)]);
        } else {
            assert_eq!(
                metadata,
                (FAT..FAT + 99).map(|lba| (lba, 1)).collect::<Vec<_>>()
            );
        }
        let data = payload(&log);
        assert_eq!(data.len(), if pairs { 392 } else { 784 });
        assert_eq!(data.iter().map(|(_, n)| n).sum::<u32>(), 100_320);
        assert!(mount.is_live());
    }
}

fn combined<const QUADS: bool>(
    mount: &FatReadMount<Disk<QUADS>>,
    entry: &FatDirEntry,
) -> Result<(Vec<u8>, PairedReads), FsError> {
    let mut seen = Vec::new();
    mount.with_paired_archive_links(|fat| {
        let body = fat
            .read_file_matching_observed(PATH, entry, &mut |part, _| {
                seen.extend_from_slice(part);
            })
            .map_err(|_| FsError::Corrupted)?;
        assert!(body == seen);
        Ok(body)
    })
}

#[cfg(feature = "protected-read-quad")]
#[test]
fn grouped_archive_uses_four_stages_and_checks_the_tail_after_batched_links() {
    for fault in [Fault::None, Fault::Io, Fault::Swap] {
        let image = Image::new(51_363_840);
        let entry = image.entry.clone();
        let log = image.reads.clone();
        let fails = !matches!(fault, Fault::None);
        let mount = FatReadMount::new(Disk::<true> { image, fail_pair: fault }).unwrap();
        let result = combined(&mount, &entry);
        let issued = payload(&log);
        assert_eq!(table(&log), [(FAT, 1), (FAT + 1, 98)]);
        if fails {
            assert_eq!(result.unwrap_err(), FsError::Device(BlockDeviceError::IoError));
            assert_eq!(issued.len(), 4);
            assert!(!mount.is_live());
            assert_eq!(combined(&mount, &entry).unwrap_err(), FsError::InvalidHandle);
            assert_eq!(payload(&log), issued);
            continue;
        }
        let (bytes, n) = result.unwrap();
        assert_eq!((n.commands, n.quads, n.pairs, n.sectors), (196, 196, 0, 100_320));
        assert_eq!(bytes.len(), entry.size as usize);
        assert_eq!(issued.len(), 196);
        for (i, command) in issued.iter().enumerate() {
            assert_eq!(*command, (FILE + i as u32 * 512, if i == 195 { 480 } else { 512 }));
        }
        for (i, sector) in bytes.chunks_exact(SECTOR).enumerate() {
            assert_eq!(sector, &[((FILE + i as u32) % 251) as u8; SECTOR]);
        }
    }
}

#[test]
fn failed_metadata_or_interrupted_pair_retires_the_entire_generation() {
    for (links, payload_fault, issued) in [
        (Fault::Io, Fault::None, 3),
        (Fault::Swap, Fault::None, 3),
        (Fault::None, Fault::Io, 4),
        (Fault::None, Fault::Swap, 4),
    ] {
        let mut image = Image::new(SMALL);
        image.fault = links;
        let (mount, entry, log) = mount(image, payload_fault);
        let old = mount.clone();
        assert_eq!(
            combined(&mount, &entry),
            Err(FsError::Device(BlockDeviceError::IoError))
        );
        assert!(!old.is_live());
        assert_eq!(table(&log), [(FAT, 1), (FAT + 1, 4)]);
        assert_eq!(payload(&log).len(), issued);
        let done = log.lock().len();
        assert_eq!(combined(&old, &entry), Err(FsError::InvalidHandle));
        assert_eq!(log.lock().len(), done);
    }
}

#[test]
fn a_fragment_stops_both_windows_and_the_observer_never_receives_padding() {
    let fragment = || {
        let mut disk = Image::new(SMALL);
        disk.link(139, 60_000);
        disk.link(60_000, 141);
        disk.header[40] = 0x81;
        disk.header[FAT as usize * SECTOR..(FAT + STRIDE) as usize * SECTOR].fill(0);
        disk
    };
    let (base, entry, _) = fragment().mount();
    let normal = read(&base, &entry, false).unwrap();
    let (trial, entry, log) = mount(fragment(), Fault::None);
    let (data, count) = combined(&trial, &entry).unwrap();
    assert!(data == normal);
    assert_eq!(count.sectors, u64::from(SMALL.div_ceil(SECTOR as u32)));
    assert!(count.pairs > 0 && count.commands > count.pairs);
    let jump = DATA + (60_000 - 2) * 8;
    assert!(payload(&log).contains(&(jump, 8)));
    assert_eq!(table(&log)[1], (FAT + STRIDE + 1, 4));
}

#[test]
fn the_selected_binding_and_every_batched_link_are_still_checked() {
    for broken in [0, 0x0fff_fff7, 0x0fff_ffff, 134] {
        let mut image = Image::new(SMALL);
        image.link(139, broken);
        let (trial, mut entry, log) = mount(image, Fault::None);
        entry.size -= 1;
        assert_eq!(combined(&trial, &entry), Err(FsError::Corrupted));
        assert!(payload(&log).is_empty());
        entry.size += 1;
        assert_eq!(combined(&trial, &entry), Err(FsError::Corrupted));
        assert_eq!(table(&log).last(), Some(&(FAT + 1, 4)));
    }
}
