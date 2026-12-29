//! A sparse FAT16 boot partition. Data sectors are generated only when read.
use orbita_fs::fat::frozen::{FatReadMount, MediaEpoch, ReadPartition};
use orbita_linux_abi::VOLUME_BYTES;
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
    },
};

const SECTORS: u32 = 262_144;
const ROOT: u32 = 129;
const DATA: u32 = ROOT + 1;
const CLUSTER: u32 = 8;
pub const SIZE: usize = 1 << 20;
const A: u16 = 4;
const B: u16 = A + (SIZE / 4096) as u16;
const LIB: u16 = B + (SIZE / 4096) as u16;
const END: u16 = LIB + VOLUME_BYTES.div_ceil(4096) as u16 - 1;

const fn sector(cluster: u16) -> u32 {
    DATA + (cluster as u32 - 2) * CLUSTER
}

#[derive(Clone, Copy, PartialEq)]
pub enum Fixture {
    Valid,
    LibraryCollision,
    ProgramCollision,
    WrongLength,
    NoPrograms,
    Unreadable,
}

#[derive(Default)]
pub struct Traffic {
    pub first: AtomicUsize,
    pub second: AtomicUsize,
    pub system: AtomicUsize,
    pub revoke: AtomicBool,
}

impl Traffic {
    pub fn payload(&self) -> [usize; 3] {
        [
            self.first.load(SeqCst),
            self.second.load(SeqCst),
            self.system.load(SeqCst),
        ]
    }
}

pub struct Partition {
    epoch: Arc<MediaEpoch>,
    traffic: Arc<Traffic>,
    fixture: Fixture,
    archive: Option<File>,
}

static NEXT: Mutex<Option<FatReadMount<Partition>>> = Mutex::new(None);

pub fn open() -> Result<FatReadMount<Partition>, &'static str> {
    NEXT.lock().unwrap().take().ok_or("no test device")
}

pub fn stage(fixture: Fixture, archive: Option<File>) -> (Arc<Traffic>, FatReadMount<Partition>) {
    let traffic = Arc::new(Traffic::default());
    let partition = Partition {
        epoch: MediaEpoch::new(SECTORS),
        traffic: traffic.clone(),
        fixture,
        archive,
    };
    let mount = FatReadMount::new(partition).unwrap();
    assert!(NEXT.lock().unwrap().replace(mount.clone()).is_none());
    (traffic, mount)
}

fn entry(bytes: &mut [u8], short: &[u8; 11], cluster: u16, size: usize) {
    bytes[..11].copy_from_slice(short);
    bytes[11] = if size == 0 { 16 } else { 32 };
    bytes[26..28].copy_from_slice(&cluster.to_le_bytes());
    bytes[28..32].copy_from_slice(&(size as u32).to_le_bytes());
}

fn link(cluster: u16) -> u16 {
    match cluster {
        0 => 0xfff8,
        1..=3 => 0xffff,
        n if n == B - 1 || n == LIB - 1 || n == END => 0xffff,
        A..=END => cluster + 1,
        _ => 0,
    }
}

impl ReadPartition for Partition {
    fn current(&self) -> Option<&Arc<MediaEpoch>> {
        Some(&self.epoch)
    }

    fn read(&mut self, lba: u32, bytes: &mut [u8]) -> bool {
        assert!(bytes.len().is_multiple_of(512) && (512..=65536).contains(&bytes.len()));
        assert!(lba + (bytes.len() / 512) as u32 <= SECTORS);
        bytes.fill(0);
        match lba {
            0 => {
                bytes[11..13].copy_from_slice(&512u16.to_le_bytes());
                bytes[13] = CLUSTER as u8;
                bytes[14] = 1;
                bytes[16] = 1;
                bytes[17] = 16;
                bytes[22] = 128;
                bytes[32..36].copy_from_slice(&SECTORS.to_le_bytes());
                bytes[510..512].copy_from_slice(&[0x55, 0xaa]);
            }
            1..=128 => {
                let start = (lba - 1) as usize * 256;
                for (i, dst) in bytes.chunks_exact_mut(2).enumerate() {
                    dst.copy_from_slice(&link((start + i) as u16).to_le_bytes());
                }
            }
            ROOT => {
                entry(bytes, b"SYSTEM     ", 2, 0);
                entry(&mut bytes[32..], b"PROGRAMS   ", 3, 0);
            }
            DATA => {
                let size = VOLUME_BYTES - usize::from(self.fixture == Fixture::WrongLength);
                entry(bytes, b"DESKTOP TAR", LIB, size);
                if self.fixture == Fixture::LibraryCollision {
                    entry(&mut bytes[32..], b"DESKTOP TAR", LIB, VOLUME_BYTES);
                    bytes[44] = 24;
                }
            }
            lba if lba == sector(3) => match self.fixture {
                Fixture::Unreadable => return false,
                Fixture::NoPrograms => {
                    entry(bytes, b"ELF        ", A, SIZE);
                    entry(&mut bytes[32..], b"SMALL      ", B, SIZE - 1);
                    entry(
                        &mut bytes[64..],
                        b"LARGE      ",
                        B,
                        super::MAX_DESKTOP_FILE + 1,
                    );
                }
                Fixture::ProgramCollision => {
                    entry(bytes, b"AURORA     ", A, SIZE);
                    entry(&mut bytes[32..], b"AURORA     ", B, SIZE);
                    bytes[44] = 8;
                }
                _ => {
                    entry(bytes, b"VIEWER     ", B, SIZE);
                    entry(&mut bytes[32..], b"AURORA     ", A, SIZE);
                }
            },
            lba if lba >= sector(LIB) => {
                let offset = (lba - sector(LIB)) as u64 * 512;
                let archive = self.archive.as_mut().expect("unexpected system payload");
                archive.seek(SeekFrom::Start(offset)).unwrap();
                let take = bytes.len().min(VOLUME_BYTES - offset as usize);
                archive.read_exact(&mut bytes[..take]).unwrap();
                self.traffic.system.fetch_add(take, SeqCst);
            }
            lba if lba >= sector(A) => {
                if lba >= sector(B) {
                    self.traffic.second.fetch_add(bytes.len(), SeqCst);
                    bytes.fill(0x55);
                } else {
                    self.traffic.first.fetch_add(bytes.len(), SeqCst);
                    bytes.fill(0xaa);
                }
                if self.traffic.revoke.load(SeqCst) {
                    self.epoch.retire();
                }
            }
            _ => panic!("unrecognised sector {lba}"),
        }
        true
    }
}
