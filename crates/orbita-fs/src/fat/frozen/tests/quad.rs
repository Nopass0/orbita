use super::*;

#[cfg(feature = "protected-file-quad")]
mod program;
#[cfg(feature = "protected-file-512k")]
mod program_512k;

struct Wide(Overlap);

impl ReadPartition for Wide {
    fn current(&self) -> Option<&Arc<MediaEpoch>> {
        self.0.current()
    }

    fn read(&mut self, lba: u32, dst: &mut [u8]) -> bool {
        self.0.read(lba, dst)
    }

    fn read_with_work(&mut self, lba: u32, dst: &mut [u8], work: &mut dyn FnMut()) -> bool {
        self.0.read_with_work(lba, dst, work)
    }
}

impl PairedReadPartition for Wide {
    const ARCHIVE_QUADS: bool = true;
    #[cfg(feature = "protected-file-quad")]
    const PROGRAM_QUADS: bool = true;
    #[cfg(feature = "protected-file-512k")]
    const PROGRAM_512K: bool = true;

    fn read_pair_with_work(
        &mut self, lba: u32, dst: &mut [u8], work: &mut dyn FnMut(),
        live: &dyn Fn(&Arc<MediaEpoch>) -> bool,
    ) -> bool {
        assert!(lba >= DATA);
        assert!((129..=512).contains(&(dst.len() / SECTOR))
            || (cfg!(feature = "protected-file-512k") && dst.len() == 1024 * SECTOR));
        for (i, part) in dst.chunks_mut(128 * SECTOR).enumerate() {
            if !self.current().is_some_and(live) || !self.read(lba + 128 * i as u32, part) {
                return false;
            }
            if i == 0 {
                work();
            }
        }
        self.current().is_some_and(live)
    }
}

#[test]
fn only_the_observed_archive_groups_four_transfers_and_stops_at_each_fat_gap() {
    for swapped in [false, true] {
        let mut disk = Partition::new(&MediaEpoch::new(SECTORS));
        Arc::get_mut(&mut disk.events).unwrap().swap = swapped;
        let mount = FatReadMount::new(Wide(Overlap(disk))).unwrap();
        let mut spans = Vec::new();
        let mut observed = Vec::new();
        let (body, reads) = mount.with_paired_volume(|fat| {
            fat.read_file_matching_observed(PATH, &Partition::entry(), &mut |bytes, active| {
                spans.push((bytes.len(), active));
                observed.extend_from_slice(bytes);
            }).map_err(error)
        }).unwrap();
        assert_eq!(body.len(), LEN);
        assert_eq!(observed, body);
        let commands = if swapped { 4 } else { 2 };
        assert_eq!(reads, PairedReads { commands, pairs: 0, quads: 1, sectors: 515 });
        if swapped {
            assert_eq!(spans, [
                (65536, true), (SECTOR, true), (SECTOR, true), (385 * SECTOR - 17, false),
            ]);
        } else {
            assert_eq!(spans, [(262144, true), (3 * SECTOR - 17, false)]);
        }
        let (plain, counts) = mount.with_paired_volume(|fat| fat.read_file(PATH).map_err(error)).unwrap();
        assert_eq!(counts, PairedReads::default());
        assert_eq!(plain, body);
        let normal = mount.with_volume(|fat| {
            fat.read_file_matching_observed(PATH, &Partition::entry(), &mut |bytes, _| {
                assert!(bytes.len() <= 65536);
            }).map_err(error)
        }).unwrap();
        assert_eq!(normal, body);
        let file = mount.open(PATH, &Partition::entry()).unwrap();
        let mut src = vec![0; LEN];
        assert_eq!(file.read_at(0, &mut src), Ok(LEN));
        assert_eq!(src, body);
    }
}

#[test]
fn no_publish_after_bad_data_or_epoch_change_on_any_transfer() {
    for change in [false, true] {
        for stage in 1..=5 {
            let disk = Partition::new(&MediaEpoch::new(SECTORS));
            let events = disk.events.clone();
            let mount = FatReadMount::new(Wide(Overlap(disk))).unwrap();
            let file = mount.open(PATH, &Partition::entry()).unwrap();
            let fail = if change { &events.change } else { &events.fail };
            fail.store(stage, Ordering::SeqCst);
            let mut observed = 0;
            let result = mount.with_paired_volume(|fat| {
                fat.read_file_matching_observed(PATH, &Partition::entry(), &mut |part, _| {
                    observed += part.len();
                }).map_err(error)
            });
            assert_eq!(result, Err(FsError::Device(BlockDeviceError::IoError)));
            assert_eq!(observed, if stage == 5 { 262144 } else { 0 });
            assert!(!mount.is_live());
            assert!(file.read_at(0, &mut [0]).is_err());
            assert!(mount.with_paired_volume(|_| Ok(())).is_err());
            assert_eq!(events.body.load(Ordering::SeqCst), stage);
        }
    }
}
