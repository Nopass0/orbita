use super::{Bulk, Probe, ReadOnlyDisk};
use crate::usb_storage::StatusBulk;
use alloc::vec;
use core::cell::Cell;

#[derive(Default)]
struct Link {
    setup: Probe,
    fault: usize,
    sent: usize,
    data: usize,
    status: usize,
    copies: usize,
}

impl Bulk for &mut Link {
    fn send(&mut self, bytes: &[u8]) -> Result<usize, &'static str> {
        (&mut self.setup).send(bytes)?;
        if self.setup.opcode == 0x28 {
            self.sent += 1;
            assert_eq!(bytes[12..17], [128, 0, 10, 0x28, 0]);
            let sectors = u16::from_be_bytes(bytes[22..24].try_into().unwrap());
            assert!((1..=128).contains(&sectors));
            assert_eq!(bytes[8..12], (u32::from(sectors) * 512).to_le_bytes());
            if self.fault == 1 {
                return Ok(30);
            }
        }
        Ok(bytes.len())
    }

    fn recv(&mut self, bytes: &mut [u8]) -> Result<usize, &'static str> {
        (&mut self.setup).recv(bytes)?;
        if self.setup.opcode == 0x28 {
            if bytes.len() == 13 {
                self.status += 1;
                match self.fault {
                    4 => return Err("CSW timeout"),
                    5 => return Ok(12),
                    6 => bytes[0] ^= 1,
                    7 => bytes[4] ^= 1,
                    8 => bytes[8] = 1,
                    9 => bytes[12] = 1,
                    10 => bytes[12] = 2,
                    11 => return Ok(14),
                    _ => {}
                }
            } else {
                self.data += 1;
                match self.fault {
                    2 => return Err("data timeout"),
                    3 => return Ok(bytes.len() - 1),
                    12 => return Ok(bytes.len() + 1),
                    _ => {}
                }
            }
        }
        Ok(bytes.len())
    }

    fn recv_with_work(&mut self, bytes: &mut [u8], work: &mut dyn FnMut()) -> Result<usize, &'static str> {
        assert!(bytes.len() >= 512);
        work();
        self.recv(bytes)
    }

    fn poll_status(&mut self, _: &mut [u8; 13]) -> Result<bool, &'static str> {
        panic!("unexpected write")
    }
}

impl StatusBulk for &mut Link {
    fn recv_staged(
        &mut self,
        dst: &mut [u8],
        work: Option<&mut dyn FnMut()>,
        accepted: &mut dyn FnMut(usize) -> Result<(), &'static str>,
        csw: &mut [u8; 13],
    ) -> Result<usize, &'static str> {
        let mut dma = vec![0; dst.len()];
        let count = match work {
            Some(work) => self.recv_with_work(&mut dma, work)?,
            None => self.recv(&mut dma)?,
        };
        if self.fault != 13 {
            accepted(count)?;
        }
        if self.fault == 14 {
            accepted(count)?;
        }
        dst.copy_from_slice(&dma);
        self.copies += 1;
        self.recv(csw)
    }
}

#[test]
fn both_paths_require_one_complete_command_and_do_not_retry_failed_media() {
    for staged in [false, true] {
        for fault in 1..=if staged { 14 } else { 12 } {
            let mut link = Link {
                fault,
                ..Link::default()
            };
            let mut disk = ReadOnlyDisk::open(&mut link).unwrap();
            let mut dst = vec![0x55; 65536];
            let mut work = 0;
            let result = disk.read_csw(1920, &mut dst, Some(&mut || work += 1), staged, &|| true, || 4);
            assert!(result.is_err(), "fault {fault}");
            assert!(dst.iter().all(|&v| v == 0));
            assert_eq!(work, usize::from(fault != 1));
            assert!(disk.read(0, &mut dst).is_err());
            assert_eq!(link.sent, 1);
            let status = usize::from(matches!(fault, 4..=11 | 13));
            assert_eq!(link.status, status);
            assert_eq!(link.copies, if staged { status } else { 0 });
        }
    }
}

#[test]
fn revocation_before_each_phase_or_before_return_stops_the_session() {
    for staged in [false, true] {
        for stop in 0..=3 {
            let mut link = Link::default();
            let mut disk = ReadOnlyDisk::open(&mut link).unwrap();
            let mut dst = [1; 512];
            let checks = Cell::new(0);
            let live = || checks.replace(checks.get() + 1) < stop;
            assert!(disk.read_csw(0, &mut dst, None, staged, &live, || 1).is_err());
            assert_eq!(dst, [0; 512]);
            assert!(disk.read(0, &mut dst).is_err());
            assert_eq!(link.sent, usize::from(stop >= 1));
            assert_eq!(link.data, usize::from(stop >= 2));
            assert_eq!(link.status, usize::from(stop >= 3));
        }
    }
}

#[test]
fn accurate_clocks_are_optional_and_never_change_bytes_or_limits() {
    for staged in [false, true] {
        let mut link = Link::default();
        let mut disk = ReadOnlyDisk::open(&mut link).unwrap();
        for (lba, len) in [(0, 0), (0, 513), (0, 66048), (1921, 65536), (u32::MAX, 512)] {
            let mut dst = vec![0xff; len];
            assert!(
                disk.read_csw(lba, &mut dst, None, staged, &|| panic!(), || panic!())
                    .is_err()
            );
            assert!(dst.iter().all(|&v| v == 0));
        }
        for len in [512, 65536, 1536] {
            for times in [[1, 3, 7, 15], [0, 0, 0, 0], [1, 4, 2, 5]] {
                let mut marks = times.into_iter();
                let mut dst = vec![0; len];
                let mut work = 0;
                let result = disk
                    .read_csw(
                        2048 - len as u32 / 512,
                        &mut dst,
                        Some(&mut || work += 1),
                        staged,
                        &|| true,
                        || marks.next().unwrap(),
                    )
                    .unwrap();
                assert_eq!(result.staged, staged);
                assert_eq!(result.bytes, len);
                assert_eq!(result.elapsed, (times[3] == 15).then_some([2, 4, 8]));
                assert_eq!(marks.next(), None);
                assert_eq!(work, 1);
                assert!(dst.iter().all(|&v| v == 0xb3));
            }
        }
        assert_eq!((link.sent, link.data, link.status), (9, 9, 9));
        assert_eq!(link.copies, if staged { 9 } else { 0 });
    }
}
