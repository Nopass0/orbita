//! Count physical ORBFS1 sector reads separately from read_at requests.
//! This fixture needs a temporary 192 MiB disk and the original APK in RAM.
extern crate std;
use crate::{Signature, storage};
use orbita_fs::{
    BlockSize, FsCapabilities, MemoryVolume, VolumeId,
    diskfs::{OrbitaDiskFs, SECTOR, SectorDevice, frozen::FrozenOrbitaFs as Frozen},
    fat::frozen::{MediaEpoch, ReadPartition},
};
use sha2::{Digest, Sha256};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
    vec,
    vec::Vec,
};

#[derive(Default)]
struct Counts {
    bytes: AtomicUsize,
    commands: AtomicUsize,
}
impl Counts {
    fn take(&self) -> (usize, usize) {
        (self.bytes.swap(0, Relaxed), self.commands.swap(0, Relaxed))
    }
}
struct Disk {
    image: Vec<u8>,
    epoch: Arc<MediaEpoch>,
    stats: Arc<Counts>,
}
impl SectorDevice for Disk {
    fn write_sector(&mut self, lba: u32, block: &[u8; SECTOR]) -> bool {
        let i = lba as usize * SECTOR;
        self.image[i..i + SECTOR].copy_from_slice(block);
        true
    }
    fn read_sector(&mut self, lba: u32, block: &mut [u8; SECTOR]) -> bool {
        let i = lba as usize * SECTOR;
        block.copy_from_slice(&self.image[i..i + SECTOR]);
        true
    }
}
impl ReadPartition for Disk {
    fn current(&self) -> Option<&Arc<MediaEpoch>> {
        Some(&self.epoch)
    }
    fn read(&mut self, lba: u32, out: &mut [u8]) -> bool {
        assert!((1..=128).contains(&(out.len() / SECTOR)));
        let i = lba as usize * SECTOR;
        out.copy_from_slice(&self.image[i..i + out.len()]);
        self.stats.bytes.fetch_add(out.len(), Relaxed);
        self.stats.commands.fetch_add(1, Relaxed);
        true
    }
}

#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK and 384 MiB of RAM"]
fn foss_disk_reads_include_the_cold_chain_check() {
    let path = "/home/user/probe.apk";
    let raw = std::fs::read(std::env::var_os("ORBITA_TELEGRAM_FOSS_APK").unwrap()).unwrap();
    assert_eq!(raw.len(), 125978938);
    let expected: [u8; 32] = Sha256::digest(&raw).into();
    let hex: std::string::String = expected.iter().map(|b| std::format!("{b:02x}")).collect();
    assert_eq!(
        hex,
        "897c16a8dcadfbd20b2bc72a92096ecb61db1b26cadaa3c209315072bcbecbbd"
    );

    let sectors = 192u32 * 2048;
    let stats = Arc::new(Counts::default());
    let mut disk = Disk {
        image: vec![0; sectors as usize * SECTOR],
        epoch: MediaEpoch::new(sectors),
        stats: stats.clone(),
    };
    OrbitaDiskFs::format(&mut disk, sectors).unwrap();
    let mut fs = OrbitaDiskFs::mount(&mut disk).unwrap();
    assert!(fs.write_file(&mut disk, path, &raw));
    drop(fs);
    drop(raw);
    let mut ram = MemoryVolume::new(
        VolumeId(1),
        BlockSize(512),
        524288,
        FsCapabilities {
            block_size: BlockSize(512),
            features: &[],
        },
    );
    let freeze = Frozen::mount(disk).unwrap();
    let report = freeze.restore(&mut ram, &["/home"], |_| true, 1);
    assert_eq!(report.failed, 0);

    let mount = stats.take();
    let before = ram.revision();
    let mut card = storage::preview(&ram, path).unwrap();
    let first = stats.take();
    assert_eq!(card.info.version_code, 49279);
    assert_eq!(card.signature(), None);
    let mut steps = 1;
    while !card.advance() {
        steps += 1;
    }
    let verify = stats.take();
    assert_eq!(card.error(), None);
    assert_eq!(card.file_sha256(), Some(expected));
    assert!(matches!(card.signature(), Some(Signature::V2(_))));
    let next = storage::preview(&ram, path).unwrap();
    assert_eq!(next.info.id, card.info.id);
    let reopened = stats.take();
    drop(next);
    assert_eq!(ram.revision(), before);
    std::println!(
        "ORBFS1 (bytes, reads) mount {mount:?}, first {first:?}, verify {verify:?} in {steps} steps, reopen {reopened:?}"
    );
    // Bounds allow coalescing and smaller requests. No second chain scan on reopen.
    assert!(mount.0 < 1 << 20);
    assert!(first.0 <= 129 << 20 && first.1 <= 13500);
    assert!(reopened.0 <= 6 << 20 && reopened.1 <= 9400);
    assert!(verify.0 <= 124 << 20 && verify.1 <= 3900);
    assert_eq!(steps, 125978938_usize.div_ceil(256 * 1024));
}
