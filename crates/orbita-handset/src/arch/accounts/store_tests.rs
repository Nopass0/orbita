use super::*;
use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};
use std::{vec, vec::Vec};

const LIMIT: usize = 1024;
const OLD: &[u8] = &[0x56; 118];
const NEW: &[u8] = &[0x32; 861];

/// Device writes reach a volatile cache. A successful barrier copies it to
/// the persistent medium. Discard the cache when simulating a power cycle.
struct Disk {
    cache: Vec<[u8; SECTOR]>,
    media: Vec<[u8; SECTOR]>,
    calls: usize,
    fail: Option<usize>,
}

impl Disk {
    fn new() -> (OrbitaDiskFs, Self) {
        let mut device = Self {
            cache: vec![[0; SECTOR]; 512],
            media: Vec::new(),
            calls: 0,
            fail: None,
        };
        OrbitaDiskFs::format(&mut device, 512).unwrap();
        let mut fs = OrbitaDiskFs::mount(&mut device).unwrap();
        assert!(publish(&mut fs, &mut device, Self::flush, OLD, LIMIT).published);
        device.calls = 0;
        (fs, device)
    }
    fn flush(&mut self) -> bool {
        self.calls += 1;
        if self.fail == Some(self.calls) {
            return false;
        }
        self.media.clone_from(&self.cache);
        true
    }
    fn after_power_cycle(&mut self) -> OrbitaDiskFs {
        self.cache.clone_from(&self.media);
        OrbitaDiskFs::mount(&mut *self).unwrap()
    }
}

impl SectorDevice for Disk {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        *out = self.cache[lba as usize];
        true
    }
    fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR]) -> bool {
        self.cache[lba as usize] = *data;
        true
    }
}

#[test]
fn account_barriers_retain_the_old_record_until_the_inode_is_durable() {
    let (mut fs, mut dev) = Disk::new();
    for len in [0, 1, 15, LIMIT + 1] {
        let result = publish(&mut fs, &mut dev, Disk::flush, &vec![0; len], LIMIT);
        assert!(!result.published && !result.io_failure);
    }
    assert_eq!(dev.calls, 0);
    let confirmed = publish(&mut fs, &mut dev, Disk::flush, NEW, LIMIT);
    assert!(confirmed.published && !confirmed.io_failure);
    // Initial barrier, new data, bitmap, published inode and reclamation.
    assert_eq!(dev.calls, 5);
    let fs = dev.after_power_cycle();
    assert_eq!(fs.read_file_checked(&mut dev, PATH, LIMIT).unwrap(), NEW);
    for n in 1..=5 {
        let (mut fs, mut dev) = Disk::new();
        dev.fail = Some(n);
        let result = publish(&mut fs, &mut dev, Disk::flush, NEW, LIMIT);
        assert!(result.io_failure);
        assert_eq!(result.published, n == 5);
        let expected = if result.published { NEW } else { OLD };
        let fs = dev.after_power_cycle();
        assert_eq!(
            fs.read_file_checked(&mut dev, PATH, LIMIT).unwrap(),
            expected
        );
    }
}

fn ram() -> MemoryVolume {
    MemoryVolume::new(
        VolumeId(1),
        BlockSize(4096),
        2048,
        FsCapabilities {
            block_size: BlockSize(4096),
            features: &[],
        },
    )
}

#[test]
fn account_mirror_preserves_physical_homes_but_never_exposes_the_verifier() {
    for path in [
        PATH,
        "/home2/user",
        "/home/users/a",
        "/home/.orbita-abcdef",
        "/root",
        "/home/.orbita-00000000000000000000000000000000/data",
        "/home/.orbita-0101010101010101010101010101010X/data",
    ] {
        assert!(!mirrored(path));
    }
    let (mut fs, mut dev) = Disk::new();
    let mut volume = ram();
    volume.create_dir_all("/home/user").unwrap();
    assert_eq!(
        fs.restore_mirror(&mut dev, &mut volume, &["/home"], mirrored)
            .failed,
        0
    );
    volume.select_desktop_home(1000, [0; 16], false).unwrap();
    volume
        .replace_file_path("/home/user/notes", b"owner")
        .unwrap();
    volume.select_desktop_home(1001, [1; 16], false).unwrap();
    assert!(volume.read_file_path("/home/user/notes").is_err());
    volume
        .replace_file_path("/home/user/notes", b"second")
        .unwrap();
    loop {
        let step = fs.poll_desktop_mirror(&mut dev, &mut volume, 1);
        assert_eq!(step.failed, 0);
        if !step.pending {
            break;
        }
    }
    assert!(dev.flush());
    let mut fs = dev.after_power_cycle();
    let mut restored = ram();
    assert_eq!(
        fs.restore_mirror(&mut dev, &mut restored, &["/home"], mirrored)
            .failed,
        0
    );
    assert!(restored.read_file_path(PATH).is_err());
    for (uid, home, expected) in [
        (1000, [0; 16], &b"owner"[..]),
        (1001, [1; 16], &b"second"[..]),
    ] {
        restored.select_desktop_home(uid, home, false).unwrap();
        assert_eq!(
            restored.read_file_path("/home/user/notes").unwrap(),
            expected
        );
        assert!(restored.read_file_path(PATH).is_err());
        assert!(restored.replace_file_path(PATH, b"tamper").is_err());
    }
    assert_eq!(fs.read_file_checked(&mut dev, PATH, LIMIT).unwrap(), OLD);
}

#[test]
fn account_commit_can_interleave_with_a_pending_home_write() {
    let (mut fs, mut dev) = Disk::new();
    let mut volume = ram();
    volume.create_dir_all("/home/user").unwrap();
    assert_eq!(
        fs.restore_mirror(&mut dev, &mut volume, &["/home"], mirrored)
            .failed,
        0
    );
    volume.select_desktop_home(1000, [0; 16], false).unwrap();
    let large = vec![0x2a; 24 * 1024];
    volume
        .replace_file_path("/home/user/large", &large)
        .unwrap();
    // Publish the two directories, then yield in the middle of a data chain.
    for _ in 0..3 {
        let step = fs.poll_desktop_mirror(&mut dev, &mut volume, 1);
        assert!(step.pending && step.failed == 0);
    }
    assert!(
        fs.read_file_checked(&mut dev, "/home/user/large", large.len())
            .is_err()
    );
    let result = publish(&mut fs, &mut dev, Disk::flush, NEW, LIMIT);
    assert!(result.published && !result.io_failure);
    volume.select_desktop_home(1001, [2; 16], false).unwrap();
    for _ in 0..128 {
        let step = fs.poll_desktop_mirror(&mut dev, &mut volume, 2);
        assert_eq!(step.failed, 0);
        if !step.pending {
            break;
        }
    }
    assert!(dev.flush());
    let fs = dev.after_power_cycle();
    assert_eq!(fs.read_file_checked(&mut dev, PATH, LIMIT).unwrap(), NEW);
    assert_eq!(
        fs.read_file_checked(&mut dev, "/home/user/large", large.len())
            .unwrap(),
        large
    );
}
