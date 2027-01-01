use super::*;
use alloc::{vec, vec::Vec};
use core::cell::Cell;

#[derive(Default, Clone, Copy)]
enum Fault {
    #[default]
    None,
    Short(usize),
    Long(usize),
    Error(usize),
    Corrupt(usize, u8),
}

#[derive(Default)]
struct Link {
    setup: Probe,
    fault: Fault,
    commands: Vec<(u32, u16)>,
    stages: usize,
    next: u32,
    left: usize,
}

impl Link {
    fn complete(&mut self, len: usize) -> Result<usize, &'static str> {
        self.stages += 1;
        match self.fault {
            Fault::Short(n) if n == self.stages => Ok(len - 1),
            Fault::Long(n) if n == self.stages => Ok(len + 1),
            Fault::Error(n) if n == self.stages => Err("USB failure"),
            _ => Ok(len),
        }
    }
}

impl Bulk for &mut Link {
    fn send(&mut self, bytes: &[u8]) -> Result<usize, &'static str> {
        (&mut self.setup).send(bytes)?;
        if self.setup.opcode != 0x28 {
            return Ok(bytes.len());
        }
        assert_eq!(self.left, 0);
        assert_eq!(bytes[12..17], [128, 0, 10, 0x28, 0]);
        assert_eq!(u32::from_le_bytes(self.setup.tag), self.commands.len() as u32 + 5);
        self.next = u32::from_be_bytes(bytes[17..21].try_into().unwrap());
        let sectors = u16::from_be_bytes(bytes[22..24].try_into().unwrap());
        assert!((257..=512).contains(&sectors)
            || (cfg!(feature = "protected-read-512k") && sectors == 1024));
        assert_eq!(bytes[8..12], (512 * u32::from(sectors)).to_le_bytes());
        self.commands.push((self.next, sectors));
        self.left = usize::from(sectors) * 512;
        self.complete(bytes.len())
    }

    fn recv_with_work(
        &mut self, bytes: &mut [u8], work: &mut dyn FnMut(),
    ) -> Result<usize, &'static str> {
        assert_eq!(self.next, self.commands.last().unwrap().0);
        work();
        self.recv(bytes)
    }

    fn recv(&mut self, bytes: &mut [u8]) -> Result<usize, &'static str> {
        if self.setup.opcode != 0x28 {
            return (&mut self.setup).recv(bytes);
        }
        if self.left > 0 {
            assert_eq!(bytes.len(), self.left.min(65536));
            self.left -= bytes.len();
            for sector in bytes.chunks_exact_mut(512) {
                sector.fill((self.next % 251) as u8);
                self.next += 1;
            }
        } else {
            assert_eq!(bytes.len(), 13);
            (&mut self.setup).recv(bytes)?;
            if let Fault::Corrupt(at, bits) = self.fault {
                bytes[at] ^= bits;
            }
        }
        self.complete(bytes.len())
    }

    fn poll_status(&mut self, _: &mut [u8; 13]) -> Result<bool, &'static str> {
        panic!("write attempted")
    }
}

#[test]
fn consecutive_full_and_partial_commands_preserve_all_sector_bits() {
    let mut link = Link::default();
    let mut disk = ReadOnlyDisk::open(&mut link).unwrap();
    let mut out = vec![0; 512 * 512];
    let mut visits = 0;
    let cases = [(2, 257), (301, 384), (685, 385), (3, 480), (777, 511), (1536, 512)];
    for (lba, count) in cases {
        let dst = &mut out[..usize::from(count) * 512];
        disk.read_quad_with_work(lba, dst, &mut || visits += 1, &|| true).unwrap();
        for (i, sector) in dst.chunks_exact(512).enumerate() {
            assert_eq!(sector, [((lba as usize + i) % 251) as u8; 512]);
        }
    }
    assert_eq!(visits, cases.len());
    assert_eq!(link.commands, cases);
    assert_eq!(link.stages, 2 * 5 + 4 * 6);
}

#[test]
fn reject_oversize_unaligned_and_cross_end_before_cbw() {
    let mut link = Link::default();
    let mut disk = ReadOnlyDisk::open(&mut link).unwrap();
    let mut out = vec![1; 513 * 512];
    for (lba, len) in [
        (0, 0), (0, 131072), (0, 131073), (0, 262143), (0, 262145), (0, 513 * 512),
        (1537, 512 * 512), (1792, 257 * 512), (u32::MAX, 512 * 512),
    ] {
        let dst = &mut out[..len];
        dst.fill(1);
        assert!(disk.read_quad_with_work(lba, dst, &mut || panic!(), &|| true).is_err());
        assert!(dst.iter().all(|b| *b == 0));
    }
    assert!(disk.read_pair_with_work(0, &mut out[..262144], &mut || panic!(), &|| true).is_err());
    assert!(disk.read(0, &mut out[..262144]).is_err());
    assert_eq!(link.stages, 0);
}

#[cfg(feature = "protected-read-512k")]
#[test]
fn program_read_requires_exact_extent_and_never_widens_archive_reads() {
    let mut link = Link::default();
    let mut disk = ReadOnlyDisk::open(&mut link).unwrap();
    let mut out = vec![1; 1025 * 512];
    for (lba, len) in [(0, 0), (0, 512 * 512), (0, 513 * 512), (0, 1024 * 512 - 1),
                       (0, 1025 * 512), (1025, 1024 * 512), (u32::MAX, 1024 * 512)] {
        let dst = &mut out[..len];
        dst.fill(1);
        assert!(disk.read_512k_with_work(lba, dst, &mut || panic!(), &|| true).is_err());
        assert!(dst.iter().all(|&b| b == 0));
    }
    let dst = &mut out[..1024 * 512];
    assert!(disk.read_quad_with_work(0, dst, &mut || panic!(), &|| true).is_err());
    assert!(disk.read_pair_with_work(0, dst, &mut || panic!(), &|| true).is_err());
    let mut visits = 0;
    disk.read_512k_with_work(1024, dst, &mut || visits += 1, &|| true).unwrap();
    for (i, sector) in dst.chunks_exact(512).enumerate() {
        assert_eq!(sector, [((1024 + i) % 251) as u8; 512]);
    }
    assert_eq!((link.stages, visits), (10, 1));
    assert_eq!(link.commands, [(1024, 1024)]);
}

fn abort(count: usize, fault: Fault, revoke: usize, expected: usize) {
    let mut link = Link { fault, ..Link::default() };
    let mut disk = ReadOnlyDisk::open(&mut link).unwrap();
    let mut dst = vec![1; count * 512];
    let checks = Cell::new(0);
    let alive = || { checks.set(checks.get() + 1); checks.get() != revoke };
    let read = match count {
        #[cfg(feature = "protected-read-512k")]
        1024 => disk.read_512k_with_work(1, &mut dst, &mut || {}, &alive),
        _ => disk.read_quad_with_work(1, &mut dst, &mut || {}, &alive),
    };
    assert!(read.is_err());
    assert!(dst.iter().all(|b| *b == 0));
    assert!(disk.read(0, &mut dst[..512]).is_err());
    assert!(disk.read_quad_with_work(1, &mut dst, &mut || panic!(), &|| true).is_err());
    assert_eq!(link.stages, expected);
}

#[test]
fn poison_on_every_incomplete_stage_lost_lease_and_bad_status() {
    for (count, stages) in [
        (257, 5), (480, 6), (512, 6),
        #[cfg(feature = "protected-read-512k")]
        (1024, 10),
    ] {
        for n in 1..=stages {
            for fault in [Fault::Short(n), Fault::Long(n), Fault::Error(n)] {
                abort(count, fault, 0, n);
            }
        }
        for n in 1..=stages + 1 {
            abort(count, Fault::None, n, n - 1);
        }
        for (i, mask) in [(0, 1), (4, 1), (8, 1), (10, 4), (12, 1), (12, 2)] {
            abort(count, Fault::Corrupt(i, mask), 0, stages);
        }
    }
}
