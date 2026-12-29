use super::*;
use alloc::vec;

struct Drive {
    volume: Vec<[u8; SECTOR]>,
    preferred: usize,
    calls: usize,
    sectors: usize,
    callbacks: usize,
    fail_batch: Option<usize>,
    fail_sector: bool,
}

impl Drive {
    fn fresh() -> (OrbitaDiskFs, Self) {
        let mut d = Drive {
            volume: vec![[0; SECTOR]; 8192],
            preferred: 512,
            calls: 0,
            sectors: 0,
            callbacks: 1,
            fail_batch: None,
            fail_sector: false,
        };
        OrbitaDiskFs::format(&mut d, 8192).unwrap();
        let fs = OrbitaDiskFs::mount(&mut d).unwrap();
        (fs, d)
    }

    fn reset(&mut self) {
        self.calls = 0;
        self.sectors = 0;
    }
}

impl SectorDevice for Drive {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        self.calls += 1;
        self.sectors += 1;
        if self.fail_sector {
            return false;
        }
        *out = self.volume[lba as usize];
        true
    }

    fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR]) -> bool {
        self.volume[lba as usize] = *data;
        true
    }

    fn preferred_read_sectors(&self) -> usize {
        self.preferred
    }

    fn read_sectors(&mut self, lba: u32, out: &mut [u8]) -> bool {
        self.calls += 1;
        self.sectors += out.len() / SECTOR;
        if self.fail_batch == Some(self.calls) {
            out.fill(0xcc);
            return false;
        }
        for (i, block) in out.as_chunks_mut::<SECTOR>().0.iter_mut().enumerate() {
            *block = self.volume[lba as usize + i];
        }
        true
    }

    fn read_sectors_with_work(
        &mut self, lba: u32, out: &mut [u8], work: &mut dyn FnMut(),
    ) -> bool {
        for _ in 0..self.callbacks {
            work();
        }
        self.read_sectors(lba, out)
    }
}

fn check(fs: &OrbitaDiskFs, d: &mut Drive, data: &[u8]) -> ScanCounts {
    d.reset();
    let mut seen = Vec::new();
    let (copy, counts) = fs.read_file_observed(d, "data", data.len(), &mut |part| {
        assert!(!part.is_empty());
        seen.extend_from_slice(part);
    }).unwrap();
    assert_eq!(counts.requests as usize, d.calls);
    assert_eq!(counts.sectors as usize, d.sectors);
    assert_eq!(copy, data);
    assert_eq!(seen, data);
    counts
}

#[test]
fn consecutive_verified_system_objects_use_nine_logical_requests_instead_of_sixty_nine() {
    for (size, baseline, requests, sectors, work) in [
        (225576, 7, 1, 448, 0),
        (1995216, 62, 8, 3959, 7 * 512 * 504),
    ] {
        let (mut fs, mut d) = Drive::fresh();
        let data: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
        assert!(fs.write_file(&mut d, "data", &data));
        d.reset();
        assert_eq!(fs.read_file_checked(&mut d, "data", size).unwrap(), data);
        assert_eq!(d.calls, baseline);
        for callbacks in 0..=2 {
            d.callbacks = callbacks;
            let callback_bytes = if callbacks == 0 { 0 } else { work };
            assert_eq!(check(&fs, &mut d, &data), ScanCounts { requests, sectors, callback_bytes });
        }
    }
}

#[test]
fn exact_size_before_io_and_fragmented_lookahead_only_observes_payloads_in_link_order() {
    let (mut fs, mut d) = Drive::fresh();
    let size = 10 * BLOCK_PAYLOAD + 17;
    let data: Vec<u8> = (0..size).map(|i| (i % 239) as u8).collect();
    assert!(fs.write_file(&mut d, "data", &data));
    let first = fs.find_inode("data").unwrap().first_block as usize;
    d.reset();
    for n in [size - 1, size + 1, usize::MAX] {
        assert!(fs.read_file_observed(&mut d, "data", n, &mut |_| panic!()).is_err());
    }
    assert_eq!(d.calls, 0);
    // Exchange two allocated data sectors and repair both predecessor links.
    d.volume.swap(first + 2, first + 8);
    d.volume[first + 1][..8].copy_from_slice(&(first as u64 + 8).to_le_bytes());
    d.volume[first + 7][..8].copy_from_slice(&(first as u64 + 2).to_le_bytes());
    for n in [0, 1, 2, 3, 64, 512, usize::MAX] {
        d.preferred = n;
        check(&fs, &mut d, &data);
    }
    d.volume[first + 10][..8].copy_from_slice(&(first as u64).to_le_bytes());
    assert_eq!(fs.read_file_observed(&mut d, "data", size, &mut |_| {}), Err(ReadFileError::Incomplete));
    d.volume[first + 1][..8].fill(0);
    assert_eq!(fs.read_file_observed(&mut d, "data", size, &mut |_| {}), Err(ReadFileError::Incomplete));
}

#[test]
fn failed_batch_never_contributes_damaged_bytes_even_if_the_callback_already_ran() {
    let (mut fs, mut d) = Drive::fresh();
    d.preferred = 3;
    let data = vec![0x5d; BLOCK_PAYLOAD * 9 - 3];
    assert!(fs.write_file(&mut d, "data", &data));
    d.fail_batch = Some(2);
    let scan = check(&fs, &mut d, &data);
    assert_eq!(scan.requests, 8);
    assert_eq!(scan.sectors, 12);
    assert_eq!(scan.callback_bytes, 3 * 504);
    d.reset();
    d.fail_sector = true;
    let mut hashed = 0;
    assert_eq!(fs.read_file_observed(&mut d, "data", data.len(), &mut |prior| {
        assert!(prior.iter().all(|&b| b == 0x5d));
        hashed += prior.len();
    }), Err(ReadFileError::Incomplete));
    assert_eq!(hashed, 3 * BLOCK_PAYLOAD);
}
