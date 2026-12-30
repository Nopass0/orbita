//! Mirrored FAT32 metadata with range reads straight from an optional
//! original APK. No large image, host mount or second APK is required.
use super::*;
use orbita_fs::{BlockSize, FsCapabilities, VolumeId, fat::frozen::MediaEpoch};

const SECTORS: u32 = 448 * 2048;
const TABLE: u32 = 896;
const ROOT: u32 = 32 + 2 * TABLE;
const DATA: u32 = ROOT + 8;
const LAST: u32 = 2 + LENGTH.div_ceil(4096) as u32;

struct Partition<T> {
    epoch: Arc<MediaEpoch>,
    body: T,
    broken_mirror: bool,
}

impl<T: FnMut(usize, &mut [u8]) -> bool + Send> ReadPartition for Partition<T> {
    fn current(&self) -> Option<&Arc<MediaEpoch>> {
        Some(&self.epoch)
    }

    fn read(&mut self, lba: u32, out: &mut [u8]) -> bool {
        assert!(out.len().is_multiple_of(512) && (512..=65536).contains(&out.len()));
        assert!(lba + (out.len() / 512) as u32 <= SECTORS);
        out.fill(0);
        if lba >= DATA {
            let at = (lba - DATA) as usize * 512;
            let n = out.len().min(LENGTH.checked_sub(at).unwrap());
            return (self.body)(at, &mut out[..n]);
        }
        for (i, sector) in out.chunks_exact_mut(512).enumerate() {
            let block = lba + i as u32;
            match block {
                0 => {
                    sector[11..13].copy_from_slice(&512u16.to_le_bytes());
                    sector[13] = 8;
                    sector[14] = 32;
                    sector[16] = 2;
                    sector[32..36].copy_from_slice(&SECTORS.to_le_bytes());
                    sector[36..40].copy_from_slice(&TABLE.to_le_bytes());
                    sector[44] = 2;
                    sector[510..].copy_from_slice(&[0x55, 0xaa]);
                }
                32..ROOT => {
                    let first = (block - 32) % TABLE * 128;
                    for (i, v) in sector.chunks_exact_mut(4).enumerate() {
                        let cluster = first + i as u32;
                        let next = match cluster {
                            0 => 0x0fff_fff8,
                            1 | 2 | LAST => 0x0fff_ffff,
                            3 if self.broken_mirror && block >= 32 + TABLE => 5,
                            3..LAST => cluster + 1,
                            _ => 0,
                        };
                        v.copy_from_slice(&next.to_le_bytes());
                    }
                }
                ROOT => {
                    sector[..11].copy_from_slice(b"TGFOSS  APK");
                    sector[11] = 32;
                    sector[26] = 3;
                    sector[28..32].copy_from_slice(&(LENGTH as u32).to_le_bytes());
                }
                _ => assert!(block < DATA),
            }
        }
        true
    }
}

fn volume(blocks: u64) -> MemoryVolume {
    let block_size = BlockSize(4096);
    let mut fs = MemoryVolume::new(
        VolumeId(1),
        block_size,
        blocks,
        FsCapabilities {
            block_size,
            features: &[],
        },
    );
    fs.create_dir_all("/home/user").unwrap();
    fs
}

fn metadata_only(broken_mirror: bool) -> FatReadMount<impl ReadPartition> {
    FatReadMount::new(Partition {
        epoch: MediaEpoch::new(SECTORS),
        broken_mirror,
        body: |_: usize, _: &mut [u8]| panic!("unexpected APK body read"),
    })
    .unwrap()
}

#[test]
fn only_one_unaliased_literal_root_file_of_the_expected_size_is_eligible() {
    let file = FatDirEntry {
        name: "tgfoss.apk".into(),
        is_dir: false,
        size: LENGTH as u32,
        first_cluster: 3,
    };
    assert_eq!(select(&[]), Err(FsError::NotFound));
    assert_eq!(select(core::slice::from_ref(&file)), Ok(&file));
    for changed in [
        FatDirEntry {
            is_dir: true,
            ..file.clone()
        },
        FatDirEntry {
            size: 0,
            ..file.clone()
        },
        FatDirEntry {
            first_cluster: 1,
            ..file.clone()
        },
        FatDirEntry {
            name: "other.apk".into(),
            ..file.clone()
        },
    ] {
        assert!(select(core::slice::from_ref(&changed)).is_err());
        assert!(select(&[file.clone(), changed]).is_err());
    }
    let duplicate = FatDirEntry {
        name: ENTRY.into(),
        first_cluster: 80,
        ..file.clone()
    };
    assert!(select(&[file, duplicate]).is_err());
}

#[test]
fn discovery_never_reads_or_registers_the_body_and_disconnect_is_permanent() {
    let mut fs = volume(65536);
    let mount = metadata_only(false);
    attach_usb_source(&mut fs, &mount).unwrap();
    assert!(fs.stat_path("/home/user/Android").is_err());
    let meta = fs.stat_path(SOURCE).unwrap();
    assert_eq!(
        (meta.uid, meta.gid, meta.size_bytes),
        (1000, 1000, LENGTH as u64)
    );
    assert_eq!(meta.permissions, InodePermissions(0o400));
    let file = fs.file_source(SOURCE).unwrap();
    assert_eq!(selected(&fs, 1000).unwrap(), SOURCE);
    assert!(selected(&fs, 1001).is_err());
    assert_eq!(file.range_len(), Some(LENGTH));
    assert!(!file.range_failed());
    mount.retire();
    assert!(selected(&fs, 1000).is_err());
    assert!(file.range_failed());
    assert!(file.read_at(0, &mut [0; 4]).is_err());
    assert_eq!(
        attach_usb_source(&mut fs, &metadata_only(false)),
        Err(FsError::AlreadyExists)
    );
    assert!(file.range_failed());
}

#[test]
fn neither_an_alias_nor_an_active_session_nor_a_full_volume_can_receive_a_projection() {
    let mount = metadata_only(false);
    let mut fs = volume(65536);
    fs.create_dir_all(DOWNLOADS).unwrap();
    fs.replace_file_path(SOURCE, b"personal").unwrap();
    assert_eq!(
        attach_usb_source(&mut fs, &mount),
        Err(FsError::AlreadyExists)
    );
    assert_eq!(fs.read_file_path(SOURCE).unwrap(), b"personal");
    assert!(selected(&fs, 1000).is_err());
    fs.remove_path(SOURCE).unwrap();
    fs.create_symlink_path(SOURCE, "/home/user/personal.apk")
        .unwrap();
    assert_eq!(
        attach_usb_source(&mut fs, &mount),
        Err(FsError::AlreadyExists)
    );
    assert_eq!(
        fs.stat_path("/home/user/personal.apk"),
        Err(FsError::NotFound)
    );
    let mut fs = volume(65536);
    fs.create_symlink_path(DOWNLOADS, "/home/user").unwrap();
    assert!(attach_usb_source(&mut fs, &mount).is_err());
    assert_eq!(
        fs.stat_path("/home/user/Telegram.apk"),
        Err(FsError::NotFound)
    );
    let mut fs = volume(65536);
    fs.select_desktop_home(1002, [2; 16], false).unwrap();
    assert_eq!(attach_usb_source(&mut fs, &mount), Err(FsError::Busy));
    let mut fs = volume(64);
    assert_eq!(attach_usb_source(&mut fs, &mount), Err(FsError::NoSpace));
    assert_eq!(fs.stat_path(SOURCE), Err(FsError::NotFound));
}

#[test]
fn a_different_signed_apk_or_a_bad_second_fat_never_passes() {
    const OTHER: &[u8] = include_bytes!("../../../../tests/application/Application.apk");
    let mut fs = volume(65536);
    fs.replace_file_path("/home/user/another.apk", OTHER)
        .unwrap();
    let plan = read_file(&mut fs, 1000, "/home/user", "another.apk", true).unwrap();
    assert!(require_pinned(&plan).is_err());
    fs.create_dir_all(DOWNLOADS).unwrap();
    fs.replace_file_path(SOURCE, OTHER).unwrap();
    assert!(prepare_file(&mut fs, 1000, "/home/user", SOURCE, true).is_err());
    fs.remove_path(SOURCE).unwrap();
    let mount = metadata_only(true);
    attach_usb_source(&mut fs, &mount).unwrap();
    assert!(
        fs.file_source(SOURCE)
            .unwrap()
            .read_at(0, &mut [0; 4])
            .is_err()
    );
}

#[cfg(unix)]
#[test]
#[ignore = "requires original ORBITA_TELEGRAM_FOSS_APK"]
fn usb_foss_register_open_revoke_and_remove_over_mirrored_fat32() {
    extern crate std;
    use core::sync::atomic::{AtomicUsize, Ordering};
    use std::{fs::File, os::unix::fs::FileExt};
    const HOME: &str = "/home/user";
    const ADD: &str = "apk-prologue --install-usb";
    const OPEN: &str = "apk-prologue --open org.telegram.messenger.beta";
    const REMOVE: &str = "apk-prologue --remove org.telegram.messenger.beta";
    let apk = File::open(std::env::var_os("ORBITA_TELEGRAM_FOSS_APK").unwrap()).unwrap();
    assert_eq!(apk.metadata().unwrap().len(), LENGTH as u64);
    let bytes = Arc::new(AtomicUsize::new(0));
    let count = bytes.clone();
    let calls = Arc::new(AtomicUsize::new(0));
    let reads = calls.clone();
    let sectors = Arc::new(AtomicUsize::new(0));
    let transferred = sectors.clone();
    let mount = FatReadMount::new(Partition {
        epoch: MediaEpoch::new(SECTORS),
        broken_mirror: false,
        body: move |at: usize, out: &mut [u8]| {
            count.fetch_add(out.len(), Ordering::Relaxed);
            reads.fetch_add(1, Ordering::Relaxed);
            // The final partial sector still reaches the USB disk in full.
            transferred.fetch_add(out.len().div_ceil(512), Ordering::Relaxed);
            apk.read_exact_at(out, at as u64).is_ok()
        },
    })
    .unwrap();
    let mut fs = volume(65536);
    attach_usb_source(&mut fs, &mount).unwrap();
    fs.select_desktop_home(1000, [0; 16], false).unwrap();
    let mut session = ProbeSession::default();
    let no_entry = |_: &Bootstrap| -> Result<(u32, String)> { panic!("no entry expected") };
    assert!(
        session
            .dispatch(&mut fs, 1001, HOME, ADD, no_entry)
            .is_err()
    );
    for extra in [" another.apk", " ", ";other"] {
        let line = format!("{ADD}{extra}");
        assert!(
            session
                .dispatch(&mut fs, 1000, HOME, &line, no_entry)
                .is_err()
        );
    }
    assert_eq!(bytes.load(Ordering::Relaxed), 0);
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    let (_, added) = session
        .dispatch(&mut fs, 1000, HOME, ADD, no_entry)
        .unwrap();
    let cold = bytes.load(Ordering::Relaxed);
    let cold_calls = calls.load(Ordering::Relaxed);
    let cold_sectors = sectors.load(Ordering::Relaxed);
    #[cfg(feature = "startup-probe-usb")]
    {
        assert!(cold_calls < 10_000);
        assert!(cold < 180_029_078);
    }
    assert!(cold >= LENGTH);
    let inspect = |plan: &Bootstrap| -> Result<(u32, String)> {
        require_pinned(plan).unwrap();
        let loader = plan.loader()?;
        assert_eq!((loader.files, loader.classes()), (6, 32710));
        let source = plan.attach.as_ref().unwrap();
        assert_eq!(source.source.path, SOURCE);
        let file = source.file.as_ref().unwrap();
        assert!(file.registered());
        file.confirm()?;
        Ok((0, "host range test".into()))
    };
    let (_, opened) = session
        .dispatch(&mut fs, 1000, HOME, OPEN, inspect)
        .unwrap();
    assert!(opened.contains("reused=true"));
    let after = bytes.load(Ordering::Relaxed);
    let warm = after - cold;
    let warm_calls = calls.load(Ordering::Relaxed) - cold_calls;
    let warm_sectors = sectors.load(Ordering::Relaxed) - cold_sectors;
    assert!((1..=3 * 65536).contains(&warm));
    mount.retire();
    assert!(
        session
            .dispatch(&mut fs, 1000, HOME, OPEN, no_entry)
            .is_err()
    );
    session
        .dispatch(&mut fs, 1000, HOME, REMOVE, no_entry)
        .unwrap();
    assert!(fs.file_source(SOURCE).unwrap().range_failed());
    assert!(
        session
            .dispatch(&mut fs, 1000, HOME, OPEN, no_entry)
            .is_err()
    );
    assert_eq!(bytes.load(Ordering::Relaxed), after);
    std::println!(
        "{added}\n{opened}\nFAT32 bytes discovery=0 cold={cold} warm={warm} revoked=0 cold_reads={cold_calls} warm_reads={warm_calls} cold_sectors={cold_sectors} warm_sectors={warm_sectors}"
    );
}
