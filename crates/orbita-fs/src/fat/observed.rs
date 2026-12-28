//! Host-only FAT32 volume with independently generated payload sectors.
//! An injected callback may be synchronous, skipped, repeated or followed
//! by a failed DMA request. The directory occupies sector 513.
use super::{
    FatDirEntry, FatError, FatVolume, SECTOR, SectorDevice,
    geometry_tests::{SparseDisk, disk},
};
use alloc::{vec, vec::Vec};

struct Medium {
    base: SparseDisk,
    entry: FatDirEntry,
    gap: Option<u32>,
    hint: usize,
    invoke: usize,
    lengths: Vec<usize>,
    fail: usize,
}

impl Medium {
    fn new(size: u32) -> Self {
        Self {
            base: disk(),
            entry: FatDirEntry {
                name: "PROGRAM.ORB".into(),
                is_dir: false,
                size,
                first_cluster: 3,
            },
            gap: None,
            hint: 128,
            invoke: 1,
            lengths: Vec::new(),
            fail: 0,
        }
    }

    fn collect(
        &mut self,
        seen: &mut Vec<u8>,
        active: &mut Vec<usize>,
    ) -> Result<Vec<u8>, FatError> {
        let entry = self.entry.clone();
        FatVolume::mount(self)?.read_file_matching_observed(
            "/program.orb",
            &entry,
            &mut |part, dma| {
                assert!(!part.is_empty());
                if dma {
                    active.push(part.len());
                }
                seen.extend_from_slice(part);
            },
        )
    }
}

impl SectorDevice for Medium {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        match lba {
            0 => return self.base.read_sector(lba, out),
            1..=512 => {
                for (index, slot) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let cluster = (lba - 1) * 128 + index as u32;
                    let next = if cluster <= 2 {
                        0x0fff_ffff
                    } else if self.gap == Some(cluster) {
                        cluster + 5
                    } else {
                        cluster + 1
                    };
                    *slot = next.to_le_bytes();
                }
            }
            513 => {
                out.fill(0);
                out[..11].copy_from_slice(b"PROGRAM ORB");
                out[11] = 0x20;
                out[26] = 3;
                out[28..32].copy_from_slice(&self.entry.size.to_le_bytes());
            }
            _ => {
                for (i, slot) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    *slot = (128 * lba + i as u32).to_le_bytes();
                }
            }
        }
        true
    }

    fn preferred_read_sectors(&self) -> usize {
        self.hint
    }

    fn read_sectors_with_work(&mut self, lba: u32, out: &mut [u8], work: &mut dyn FnMut()) -> bool {
        self.lengths.push(out.len());
        for _ in 0..self.invoke {
            work();
        }
        if self.lengths.len() == self.fail {
            out.fill(0xff);
            return false;
        }
        self.read_sectors(lba, out)
    }

    fn write_sector(&mut self, _: u32, _: &[u8; SECTOR]) -> bool {
        panic!("unexpected write")
    }
}

#[test]
fn callbacks_consume_the_exact_file_once_even_across_fragmented_and_padded_reads() {
    for size in [
        0, 1, 511, 512, 513, 65535, 65536, 65537, 262144, 262145, 537113,
    ] {
        for gap in [None, Some(5), Some(130)] {
            let mut medium = Medium::new(size);
            medium.gap = gap;
            let expected = FatVolume::mount(&mut medium)
                .unwrap()
                .read_file("/program.orb")
                .unwrap();
            assert_eq!(expected.len(), size as usize);
            for invoke in [0, 1, 2] {
                medium.invoke = invoke;
                medium.lengths.clear();
                let (mut seen, mut active) = (Vec::new(), Vec::new());
                let file = medium.collect(&mut seen, &mut active).unwrap();
                assert_eq!(seen, expected);
                assert_eq!(file, expected);
                if invoke == 0 || size == 0 {
                    assert!(active.is_empty());
                } else {
                    assert_eq!(active, medium.lengths[..medium.lengths.len() - 1]);
                }
            }
        }
    }
}

#[test]
fn bounded_requests_follow_physical_runs_and_exclude_the_final_padding() {
    let mut disk = Medium::new(2 * 262144 + 73);
    disk.hint = usize::MAX;
    let (mut seen, mut active) = (Vec::new(), Vec::new());
    disk.collect(&mut seen, &mut active).unwrap();
    assert_eq!(disk.lengths, [262144, 262144, SECTOR]);
    assert_eq!(active, [262144, 262144]);
    assert_eq!(seen.len(), 2 * 262144 + 73);
    disk.entry.size = 5 * SECTOR as u32 + 1;
    disk.lengths.clear();
    disk.gap = Some(4);
    let file = disk.collect(&mut Vec::new(), &mut Vec::new()).unwrap();
    assert_eq!(disk.lengths, [2 * SECTOR, 4 * SECTOR]);
    assert_eq!(file[2 * SECTOR..][..4], (520u32 * 128).to_le_bytes());
    disk.lengths.clear();
    disk.hint = 0;
    disk.collect(&mut Vec::new(), &mut Vec::new()).unwrap();
    assert_eq!(disk.lengths, vec![SECTOR; 6]);
}

#[test]
fn a_late_error_never_visits_or_returns_failed_bytes() {
    for fail in 1..=4 {
        for invoke in [0, 1, 2] {
            let mut disk = Medium::new(3 * 65536 + 1);
            disk.fail = fail;
            disk.invoke = invoke;
            let (mut seen, mut active) = (Vec::new(), Vec::new());
            assert_eq!(disk.collect(&mut seen, &mut active), Err(FatError::Io));
            assert_eq!(disk.lengths.len(), fail);
            let good = (fail - 1) * 65536;
            assert!(seen.len() <= good);
            let expected = FatVolume::mount(&mut disk)
                .unwrap()
                .read_file("/program.orb")
                .unwrap();
            assert_eq!(&expected[..seen.len()], seen.as_slice());
        }
    }
}

#[test]
fn binding_mismatch_never_starts_an_observed_read() {
    let mut disk = Medium::new(120000);
    let mut changed = disk.entry.clone();
    changed.size += 1;
    let result = FatVolume::mount(&mut disk)
        .unwrap()
        .read_file_matching_observed("/program.orb", &changed, &mut |_, _| {
            panic!("unexpected callback")
        });
    assert_eq!(result, Err(FatError::NotFound));
    assert!(disk.lengths.is_empty());
}
