use super::*;
use orbita_fs::diskfs::SectorDevice;
use std::{fs::File, io::Read, time::Instant};

const SECTOR: usize = 512;
const BODY: u32 = 134;

// A FAT16 directory and one exact chain. Payload is read directly from
// the local system-only archive or generated for early failure tests.
#[derive(Default)]
struct Medium {
    file: Option<File>,
    callback: usize,
    fail: usize,
    corrupt: Option<usize>,
    calls: usize,
    transferred: usize,
}

impl Medium {
    fn entry() -> FatDirEntry {
        FatDirEntry {
            name: "DESKTOP.TAR".into(), is_dir: false, first_cluster: 3, size: VOLUME_BYTES as u32,
        }
    }

    fn read(&mut self) -> Result<DesktopTransfer, FsError> {
        DesktopTransfer::read(&mut FatVolume::mount(self).unwrap(), &Self::entry())
    }
}

impl SectorDevice for Medium {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR]) -> bool {
        out.fill(0);
        match lba {
            0 => {
                out[11..13].copy_from_slice(&512u16.to_le_bytes());
                out[13] = 4;
                out[14] = 1;
                out[16] = 1;
                out[17] = 16;
                out[22] = 128;
                out[32..36].copy_from_slice(&120130u32.to_le_bytes());
                out[510..].copy_from_slice(&[0x55, 0xaa]);
            }
            1..=128 => {
                let last = 2 + VOLUME_BYTES.div_ceil(4 * SECTOR);
                for (index, cell) in out.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    let cluster = (lba as usize - 1) * 256 + index;
                    let next = if (3..last).contains(&cluster) { cluster as u16 + 1 } else { 0xffff };
                    cell.copy_from_slice(&next.to_le_bytes());
                }
            }
            129 => {
                out[..11].copy_from_slice(b"SYSTEM     ");
                out[11] = 0x10;
                out[26] = 2;
            }
            130 => {
                out[..11].copy_from_slice(b"DESKTOP TAR");
                out[11] = 0x20;
                out[26] = 3;
                out[28..32].copy_from_slice(&(VOLUME_BYTES as u32).to_le_bytes());
            }
            131..=133 => {}
            _ => panic!("payload outside the checked observer path"),
        }
        true
    }

    fn preferred_read_sectors(&self) -> usize { 512 }

    fn read_sectors_with_work(&mut self, lba: u32, out: &mut [u8], work: &mut dyn FnMut()) -> bool {
        assert_eq!(lba, BODY + (self.transferred / SECTOR) as u32);
        self.calls += 1;
        for _ in 0..self.callback { work(); }
        if self.fail == self.calls {
            out.fill(0xa5);
            return false;
        }
        if let Some(file) = &mut self.file {
            file.read_exact(out).unwrap();
        } else {
            out.fill(0);
        }
        if let Some(at) = self.corrupt.and_then(|p| p.checked_sub(self.transferred))
            && let Some(byte) = out.get_mut(at)
        {
            *byte ^= 1;
        }
        self.transferred += out.len();
        true
    }

    fn write_sector(&mut self, _: u32, _: &[u8; SECTOR]) -> bool {
        panic!("unexpected write")
    }
}

#[test]
fn reject_gaps_duplicate_or_missing_observations_and_unrelated_storage() {
    let bytes = [1, 2, 3, 4];
    let mut check = Observer::default();
    assert!(!check.complete(&bytes));
    check.visit(&bytes[..2], true);
    check.visit(&bytes[3..], false);
    assert!(check.failed);
    let mut check = Observer::default();
    check.visit(&bytes[..2], false);
    check.visit(&bytes[..2], true);
    assert!(check.failed);
    let mut check = Observer::default();
    check.visit(&bytes, false);
    assert!(!check.complete(&bytes));
    let copy = alloc::boxed::Box::new(bytes);
    check.visit(&copy[..1], false);
    assert!(check.failed);
}

#[test]
fn wrong_entry_and_failed_copy_cannot_finish_a_transfer() {
    let mut disk = Medium::default();
    for case in 0..4 {
        let mut entry = Medium::entry();
        match case {
            0 => entry.name = "other.tar".into(),
            1 => entry.size -= 1,
            2 => entry.is_dir = true,
            _ => entry.first_cluster += 1,
        }
        assert!(DesktopTransfer::read(&mut FatVolume::mount(&mut disk).unwrap(), &entry).is_err());
        assert_eq!(disk.calls, 0);
    }
    for callback in 0..=2 {
        for fail in 1..=2 {
            let mut disk = Medium { callback, fail, ..Medium::default() };
            assert!(matches!(disk.read(), Err(FsError::Corrupted)));
            assert_eq!(disk.calls, fail);
            assert_eq!(disk.transferred, (fail - 1) * 512 * SECTOR);
        }
    }
}

#[test]
#[ignore = "requires the pinned local system-only volume"]
fn pinned_fat_transfer_binds_only_the_original_live_allocation() {
    let path = std::env::var_os("ORBITA_DESKTOP_SYSTEM_VOLUME").unwrap();
    let medium = |callback| Medium {
        file: Some(File::open(&path).unwrap()), callback, ..Medium::default()
    };
    for callback in [0, 2] {
        let mut disk = medium(callback);
        let pin = Once::new();
        let started = Instant::now();
        let pending = disk.read().unwrap();
        assert_eq!(disk.transferred, VOLUME_BYTES);
        let active = pending.callback_bytes();
        assert_eq!(active, if callback == 0 { 0 } else { 51_118_080 });
        let address = pending.bytes.as_ptr();
        let mut volume = pending.finish(&pin).unwrap();
        let opened_us = started.elapsed().as_micros();
        assert_eq!(volume.as_ptr(), address);
        assert_eq!(pin.get(), Some(&VOLUME_SHA256));
        assert_eq!(Arc::strong_count(&volume), 1);
        let started = Instant::now();
        let system = DesktopSystem::new(volume.clone()).unwrap();
        let admission_ns = started.elapsed().as_nanos();
        assert!(system.reused_transfer());
        assert!(Arc::ptr_eq(system.version(), &volume));
        drop(system);
        let witness = Arc::downgrade(&volume);
        Arc::make_mut(&mut volume);
        assert!(witness.upgrade().is_none());
        let started = Instant::now();
        assert!(!DesktopSystem::new(volume.clone()).unwrap().reused_transfer());
        std::println!("desktop-volume callback_bytes={active} opened_us={opened_us} reused_ns={admission_ns} rehash_us={}",
            started.elapsed().as_micros());
        Arc::make_mut(&mut volume)[0] ^= 1;
        assert!(DesktopSystem::new(volume).is_err());
    }

    let mut disk = medium(1);
    let pin = Once::new();
    pin.call_once(|| [0xff; 32]);
    assert!(disk.read().unwrap().finish(&pin).is_err());
    assert_eq!(pin.get(), Some(&[0xff; 32]));
    let pin = Once::new();
    let mut disk = medium(1);
    disk.corrupt = Some(VOLUME_BYTES - 1);
    assert!(disk.read().unwrap().finish(&pin).is_err());
    assert!(pin.get().is_none());
    assert!(VERIFIED.lock().upgrade().is_none());
}
