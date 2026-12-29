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

#[cfg(feature = "protected-read-pair")]
mod pair {
    use super::*;
    use alloc::{vec, vec::Vec};
    use core::cell::Cell;

    #[derive(Default)]
    struct Link {
        setup: Probe,
        fault: usize,
        stages: usize,
        commands: Vec<(u32, u16)>,
    }

    impl Bulk for &mut Link {
        fn send(&mut self, bytes: &[u8]) -> Result<usize, &'static str> {
            (&mut self.setup).send(bytes)?;
            if self.setup.opcode == 0x28 {
                assert_eq!(self.stages, self.commands.len() * 4);
                assert_eq!(bytes[12..17], [128, 0, 10, 0x28, 0]);
                assert_eq!(u32::from_le_bytes(self.setup.tag), self.commands.len() as u32 + 5);
                let lba = u32::from_be_bytes(bytes[17..21].try_into().unwrap());
                let sectors = u16::from_be_bytes(bytes[22..24].try_into().unwrap());
                assert_eq!(bytes[8..12], (512 * u32::from(sectors)).to_le_bytes());
                assert!((129..=256).contains(&sectors));
                self.commands.push((lba, sectors));
                self.stages += 1;
                if self.fault == 1 { return Ok(30); }
            }
            Ok(bytes.len())
        }

        fn recv_with_work(
            &mut self, bytes: &mut [u8], work: &mut dyn FnMut(),
        ) -> Result<usize, &'static str> {
            assert_eq!(self.stages % 4, 1);
            assert_eq!(bytes.len(), 65536);
            work();
            self.recv(bytes)
        }

        fn recv(&mut self, bytes: &mut [u8]) -> Result<usize, &'static str> {
            if self.setup.opcode != 0x28 {
                return (&mut self.setup).recv(bytes);
            }
            let stage = self.stages % 4;
            self.stages += 1;
            match stage {
                1 | 2 => {
                    let (lba, n) = *self.commands.last().unwrap();
                    let second = stage == 2;
                    assert_eq!(bytes.len(), if second { n as usize * 512 - 65536 } else { 65536 });
                    for (s, sector) in bytes.chunks_exact_mut(512).enumerate() {
                        sector.fill((lba as usize + s + if second { 128 } else { 0 }) as u8);
                    }
                    if self.fault == stage + 4 { return Err("disconnected"); }
                }
                3 => {
                    assert_eq!(bytes.len(), 13);
                    (&mut self.setup).recv(bytes)?;
                    match self.fault {
                        7 => bytes[0] ^= 1,
                        8 => bytes[4] ^= 1,
                        9 => bytes[8] = 1,
                        10 => bytes[12] = 1,
                        11 => bytes[12] = 2,
                        12 => return Err("status lost"),
                        _ => {}
                    }
                }
                _ => panic!("unexpected USB read"),
            }
            Ok(bytes.len() - usize::from(self.fault == stage + 1))
        }

        fn poll_status(&mut self, _: &mut [u8; 13]) -> Result<bool, &'static str> {
            panic!("write attempted")
        }
    }

    #[test]
    fn repeated_pairs_and_odd_tail_share_one_status_per_command() {
        let mut link = Link::default();
        let mut disk = ReadOnlyDisk::open(&mut link).unwrap();
        let mut out = vec![0; 131072];
        let mut visits = 0;
        for (lba, count) in [(2, 256), (258, 256), (514, 255), (1919, 129)] {
            let span = &mut out[..count * 512];
            disk.read_pair_with_work(lba, span, &mut || visits += 1, &|| true).unwrap();
            for (i, sector) in span.chunks_exact(512).enumerate() {
                assert_eq!(sector, [(lba as usize + i) as u8; 512]);
            }
        }
        assert_eq!(visits, 4);
        assert_eq!(link.stages, 16);
        assert_eq!(link.commands, [(2, 256), (258, 256), (514, 255), (1919, 129)]);
    }

    #[test]
    fn invalid_ranges_and_ordinary_requests_cannot_start_a_pair() {
        let mut link = Link::default();
        let mut disk = ReadOnlyDisk::open(&mut link).unwrap();
        let mut bytes = vec![1; 257 * 512];
        for (lba, len) in [
            (0, 0), (0, 65536), (0, 65537), (0, 131071), (0, 257 * 512),
            (1920, 129 * 512), (u32::MAX, 131072),
        ] {
            let dst = &mut bytes[..len];
            dst.fill(1);
            assert!(disk.read_pair_with_work(lba, dst, &mut || panic!(), &|| true).is_err());
            assert!(dst.iter().all(|b| *b == 0));
        }
        assert!(disk.read(0, &mut bytes[..131072]).is_err());
        assert!(disk.read_with_work(0, &mut bytes[..131072], &mut || panic!()).is_err());
        assert_eq!(link.stages, 0);
    }

    #[test]
    fn retire_on_short_io_status_error_or_revocation_at_any_boundary() {
        for (fault, revoke) in (1..=12).map(|n| (n, 0)).chain((1..=5).map(|n| (0, n))) {
            let mut link = Link { fault, ..Link::default() };
            let mut disk = ReadOnlyDisk::open(&mut link).unwrap();
            let mut dst = vec![1; 131072];
            let checks = Cell::new(0);
            let alive = || { checks.set(checks.get() + 1); checks.get() != revoke };
            assert!(disk.read_pair_with_work(1, &mut dst, &mut || {}, &alive).is_err());
            assert!(dst.iter().all(|b| *b == 0));
            assert!(disk.read(0, &mut dst[..512]).is_err());
            assert!(disk.read_pair_with_work(1, &mut dst, &mut || panic!(), &|| true).is_err());
            let expected = match fault {
                0 => revoke - 1,
                1 => 1,
                2 | 5 => 2,
                3 | 6 => 3,
                _ => 4,
            };
            assert_eq!(link.stages, expected);
        }
    }
}

#[cfg(feature = "protected-read-quad")]
mod quad;

#[cfg(feature = "protected-csw")]
mod status;
