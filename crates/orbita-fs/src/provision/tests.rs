use super::*;
use crate::diskfs::OrbitaDiskFs;
use alloc::collections::BTreeMap;

#[derive(Default, Clone)]
struct TestDisk {
    blocks: BTreeMap<u32, [u8; 512]>,
    writes: usize,
    fail: Option<u32>,
}
impl SectorDevice for TestDisk {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; 512]) -> bool {
        if Some(lba) == self.fail {
            return false;
        }
        *out = self.blocks.get(&lba).copied().unwrap_or([0; 512]);
        true
    }
    fn write_sector(&mut self, lba: u32, data: &[u8; 512]) -> bool {
        self.writes += 1;
        self.blocks.insert(lba, *data);
        true
    }
}

const ID: [u8; 16] = [1, 2, 3, 4, 5, 6, 7, 0x48, 0x84, 10, 11, 12, 13, 14, 15, 16];

fn fresh() -> (TestDisk, Layout) {
    let layout = Layout::system(256 * MIB, ID, 64).unwrap();
    let mut disk = TestDisk::default();
    layout
        .metadata(|at, data| disk.write_sectors(at, data).then_some(()).ok_or(()))
        .unwrap();
    assert_eq!(disk.writes, 67);
    (disk, layout)
}

#[test]
fn system_plan_needs_room_for_secondary_gpt_and_whole_volumes() {
    let sectors = DATA_START + MIN_DATA_MIB * MIB + TAIL;
    let p = Layout::system(sectors, ID, MIN_DATA_MIB).unwrap();
    assert_eq!(p.esp().sectors(), 96 * MIB);
    assert_eq!(
        p.data().unwrap().first(),
        p.esp().first() + p.esp().sectors()
    );
    assert_eq!(Layout::max_data_mib(sectors - 1), MIN_DATA_MIB - 1);
    for s in [0, 1, 33, DATA_START, sectors - 1] {
        assert!(Layout::system(s, ID, MIN_DATA_MIB).is_none());
    }
    for mib in [0, MIN_DATA_MIB - 1, MIN_DATA_MIB + 1, u32::MAX] {
        assert!(Layout::system(sectors, ID, mib).is_none());
    }
    assert!(Layout::system(u32::MAX, [0; 16], MIN_DATA_MIB).is_none());
    assert_eq!(Layout::max_data_mib(u32::MAX), MAX_DATA_MIB);
}

#[test]
fn exact_boot_identity_and_both_tables_are_needed_without_any_writes() {
    let (mut disk, layout) = fresh();
    let read =
        |disk: &mut TestDisk| Layout::installed(disk, layout.sectors().into(), layout.esp_guid());
    assert_eq!(read(&mut disk), Some(layout));
    assert!(Layout::installed(&mut disk, layout.sectors().into(), ID).is_none());
    assert!(Layout::installed(&mut disk, layout.sectors() as u64 + 1, layout.esp_guid()).is_none());
    assert!(Layout::installed(&mut disk, 1u64 << 32, layout.esp_guid()).is_none());
    let before = disk.writes;
    for key in disk.blocks.keys().copied().collect::<Vec<_>>() {
        disk.fail = Some(key);
        assert_eq!(read(&mut disk), None);
        disk.fail = None;
        disk.blocks.get_mut(&key).unwrap()[208] ^= 0x80;
        assert_eq!(read(&mut disk), None);
        disk.blocks.get_mut(&key).unwrap()[208] ^= 0x80;
    }
    assert_eq!(before, disk.writes);
}

#[test]
fn setup_media_never_yield_a_persistent_partition() {
    let setup = Layout::setup(ID).unwrap();
    let mut disk = TestDisk::default();
    setup
        .metadata(|at, data| disk.write_sectors(at, data).then_some(()).ok_or(()))
        .unwrap();
    assert!(setup.matches(&mut disk));
    assert_eq!(setup.data(), None);
    assert!(Layout::installed(&mut disk, setup.sectors().into(), setup.esp_guid()).is_none());
}

#[test]
fn partition_checks_all_sectors_before_first_transfer_and_survives_remount() {
    let (mut disk, layout) = fresh();
    let data = layout.data().unwrap();
    let end = data.sectors();
    let before = disk.writes;
    {
        let mut view = data.view(&mut disk);
        assert!(!view.write_sectors(end - 1, &[1; 1024]));
        assert!(!view.write_sectors(0, &[1; 513]));
        assert!(!view.write_sector(u32::MAX, &[1; 512]));
        assert!(!view.read_sectors(end - 1, &mut [1; 1024]));
        assert!(!view.read_sector(end, &mut [1; 512]));
        assert!(!view.read_sectors(1, &mut []));
    }
    assert_eq!(before, disk.writes);
    let mut view = data.view(&mut disk);
    OrbitaDiskFs::format(&mut view, end).unwrap();
    let mut fs = OrbitaDiskFs::mount_for_device(&mut view, end.into()).unwrap();
    assert!(fs.write_file(&mut view, "/boot/proof", b"abc123"));
    let boot = Layout::installed(&mut disk, layout.sectors().into(), layout.esp_guid()).unwrap();
    let mut reopened = boot.data().unwrap().view(&mut disk);
    let fs = OrbitaDiskFs::mount_for_device(&mut reopened, end.into()).unwrap();
    assert_eq!(
        fs.read_file(&mut reopened, "/boot/proof").unwrap(),
        b"abc123"
    );
    assert!(disk.blocks.keys().copied().all(|i| i < 34
        || i >= layout.sectors() - TAIL
        || (data.first()..data.first() + end).contains(&i)));
}

#[test]
fn stop_publishing_after_an_io_error() {
    let (_, layout) = fresh();
    let mut attempts = Vec::new();
    assert_eq!(
        layout.metadata(|at, _| {
            attempts.push(at);
            if at == 2 { Err("io") } else { Ok(()) }
        }),
        Err("io")
    );
    assert_eq!(attempts, [layout.sectors() - TAIL, layout.sectors() - 1, 2]);
}
