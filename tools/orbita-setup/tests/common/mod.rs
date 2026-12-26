//! A sparse block device with fault injection. No host disks.
use orbita_fs::diskfs::SectorDevice;
use orbita_setup::Volume;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const ID: [u8; 16] = [1, 2, 3, 4, 5, 6, 7, 0x48, 0x80, 10, 11, 12, 13, 14, 15, 16];

#[derive(Default)]
pub struct Sparse {
    pub data: BTreeMap<u32, [u8; 512]>,
    pub writes: u32,
    pub flushes: u32,
    pub fail_at: Option<u32>,
    pub read_fail: Option<u32>,
    pub corrupt: Option<u32>,
    pub flush_fail: bool,
}

impl SectorDevice for Sparse {
    fn read_sector(&mut self, i: u32, b: &mut [u8; 512]) -> bool {
        if self.read_fail == Some(i) {
            return false;
        }
        b.copy_from_slice(self.data.get(&i).unwrap_or(&[0; 512]));
        true
    }
    fn write_sector(&mut self, i: u32, b: &[u8; 512]) -> bool {
        if self.fail_at == Some(i) {
            return false;
        }
        self.writes += 1;
        let mut copy = *b;
        if self.corrupt == Some(i) {
            copy[0] ^= 0x20;
        }
        self.data.insert(i, copy);
        true
    }
}
impl Volume for Sparse {
    fn flush(&mut self) -> bool {
        self.flushes += 1;
        !self.flush_fail
    }
}
pub fn pe(len: usize, byte: u8) -> Vec<u8> {
    let mut bytes = vec![byte; len];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[60..64].copy_from_slice(&80u32.to_le_bytes());
    bytes[80..86].copy_from_slice(b"PE\0\0\x64\x86");
    bytes[104..106].copy_from_slice(&[11, 2]);
    bytes[172..174].copy_from_slice(&[10, 0]);
    bytes
}

pub fn manifest(demo: &[u8], system: &[u8]) -> orbita_setup::payload::Manifest {
    let mut m = b"OrbitaSetup-v1\0\0".to_vec();
    for bytes in [demo, system] {
        m.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        m.extend_from_slice(&Sha256::digest(bytes));
    }
    orbita_setup::payload::Manifest(m.try_into().unwrap())
}
