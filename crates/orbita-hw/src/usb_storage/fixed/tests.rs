use super::*;
use crate::usb_control::{DataStage, SetupPacket};

#[derive(Default)]
struct Probe {
    fault: u8,
    tag: [u8; 4],
    opcode: u8,
    started: usize,
}

impl Bulk for &mut Probe {
    fn send(&mut self, bytes: &[u8]) -> Result<usize, &'static str> {
        assert_eq!(bytes.len(), 31);
        assert_eq!(&bytes[..4], b"USBC");
        self.tag.copy_from_slice(&bytes[4..8]);
        self.opcode = bytes[15];
        assert!(matches!(self.opcode, 0x12 | 0 | 0x25 | 0x1a | 0x28));
        if self.opcode == 0x1a {
            assert_eq!(&bytes[15..21], &[0x1a, 8, 0x3f, 0, 4, 0]);
            assert_eq!(&bytes[8..15], &[4, 0, 0, 0, 128, 0, 6]);
        }
        self.started += 1;
        Ok(31)
    }

    fn recv(&mut self, bytes: &mut [u8]) -> Result<usize, &'static str> {
        bytes.fill(0);
        if bytes.len() == 13 {
            bytes[..4].copy_from_slice(b"USBS");
            bytes[4..8].copy_from_slice(&self.tag);
            match (self.opcode, self.fault) {
                (0x1a, 7) => bytes[12] = 1,
                (0x1a, 8) => bytes[4] ^= 1,
                (0x1a, 9) => bytes[8] = 1,
                (0x28, 11) => bytes[12] = 1,
                _ => {}
            }
        } else {
            match self.opcode {
                0x12 => {
                    bytes[1] = if self.fault == 1 { 0x80 } else { 0 };
                    bytes[4] = if self.fault == 2 { 30 } else { 31 };
                }
                0x25 => {
                    bytes[..4].copy_from_slice(&2047u32.to_be_bytes());
                    bytes[4..].copy_from_slice(&512u32.to_be_bytes());
                }
                0x1a => {
                    bytes.copy_from_slice(&[63, 0, 0x80, 0]);
                    match self.fault {
                        3 => bytes[0] = 2,
                        4 => bytes[1] = 1,
                        5 => bytes[2] = 0,
                        6 => bytes[3] = 8,
                        10 => return Ok(3),
                        _ => {}
                    }
                }
                0x28 => bytes.fill(0xb3),
                _ => panic!("unexpected data"),
            }
        }
        Ok(bytes.len())
    }

    fn recv_with_work(
        &mut self,
        bytes: &mut [u8],
        work: &mut dyn FnMut(),
    ) -> Result<usize, &'static str> {
        assert_eq!(self.opcode, 0x28);
        assert_eq!(bytes.len(), 512);
        work();
        self.recv(bytes)
    }

    fn poll_status(&mut self, _: &mut [u8; 13]) -> Result<bool, &'static str> {
        panic!("write attempted")
    }
}

#[test]
fn one_lun_and_fixed_direct_access_with_explicit_write_protection() {
    let request = SetupPacket::storage_max_lun(7);
    assert_eq!(request.to_bytes(), [0xa1, 0xfe, 0, 0, 7, 0, 1, 0]);
    assert_eq!(request.data_stage(), DataStage::In(1));
    let mut probe = Probe::default();
    let mut disk = ReadOnlyDisk::open(&mut probe).unwrap();
    assert_eq!(disk.capacity(), 2048);
    let mut sector = [0; 512];
    disk.read(2047, &mut sector).unwrap();
    assert_eq!(sector, [0xb3; 512]);
    assert!(disk.read(2048, &mut sector).is_err());
    assert_eq!(sector, [0; 512]);
    assert_eq!(probe.started, 5);
}

#[test]
fn ambiguous_or_mutable_media_are_refused_without_reading_payload() {
    for fault in 1..=10 {
        let mut probe = Probe { fault, ..Probe::default() };
        assert!(ReadOnlyDisk::open(&mut probe).is_err());
        assert_ne!(probe.opcode, 0x28);
        assert_eq!(probe.started, if fault < 3 { 3 } else { 4 });
    }
}

#[test]
fn failed_command_cannot_release_a_partial_buffer_or_retry() {
    let mut probe = Probe { fault: 11, ..Probe::default() };
    let mut disk = ReadOnlyDisk::open(&mut probe).unwrap();
    let mut sector = [1; 512];
    for _ in 0..2 {
        assert!(disk.read(1, &mut sector).is_err());
        assert_eq!(sector, [0; 512]);
    }
    assert_eq!(probe.started, 5);
}

#[test]
fn overlap_preserves_bounds_completion_and_fault_retirement() {
    for fault in [0, 11] {
        let mut probe = Probe { fault, ..Probe::default() };
        let mut disk = ReadOnlyDisk::open(&mut probe).unwrap();
        let mut sector = [5; 512];
        assert!(disk.read_with_work(2048, &mut sector, &mut || panic!()).is_err());
        assert_eq!(sector, [0; 512]);
        let mut visits = 0;
        let done = disk.read_with_work(2047, &mut sector, &mut || visits += 1);
        assert_eq!(visits, 1);
        if fault == 0 {
            assert_eq!(done, Ok(()));
            assert_eq!(sector, [0xb3; 512]);
        } else {
            assert!(done.is_err());
            assert_eq!(sector, [0; 512]);
            assert!(disk.read_with_work(2047, &mut sector, &mut || panic!()).is_err());
        }
        assert_eq!(probe.started, 5);
    }
}
