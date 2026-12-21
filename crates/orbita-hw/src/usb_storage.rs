//! USB Bulk-Only Transport for a single direct-access LUN. No partition
//! discovery or writes are attempted by the transport itself.
use core::convert::TryInto;

/// USB connection that UEFI actually used to load the image.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct BootDevice {
    /// Device and function on the root PCI bus.
    pub pci: (u8, u8),
    /// Zero-based USB port from the firmware path.
    pub port: u8,
    /// Start of the EFI partition, in 512-byte sectors.
    pub first: u32,
    /// EFI partition capacity.
    pub sectors: u32,
}

impl BootDevice {
    /// Accept exactly ACPI root → PCI → USB → partition → End.
    /// Reject non-root PCI controllers, hubs and multi-instance paths.
    pub fn parse(mut path: &[u8]) -> Option<Self> {
        fn node<'a>(path: &mut &'a [u8], ty: u8, subtype: u8, len: usize) -> Option<&'a [u8]> {
            let b = path.get(..len)?;
            if b[..4] != [ty, subtype, len as u8, 0] {
                return None;
            }
            *path = &path[len..];
            Some(b)
        }
        let root = node(&mut path, 2, 1, 12)?;
        if !matches!(
            u32::from_le_bytes(root[4..8].try_into().ok()?),
            0x0a0341d0 | 0x0a0841d0
        ) || root[8..] != [0; 4]
        {
            return None;
        }
        let pci = node(&mut path, 1, 1, 6)?;
        if pci[4] > 7 || pci[5] > 31 {
            return None;
        }
        let port = node(&mut path, 3, 5, 6)?[4];
        let hd = node(&mut path, 4, 1, 42)?;
        node(&mut path, 0x7f, 0xff, 4)?;
        let number = u32::from_le_bytes(hd[4..8].try_into().ok()?);
        let first = u32::try_from(u64::from_le_bytes(hd[8..16].try_into().ok()?)).ok()?;
        let sectors = u32::try_from(u64::from_le_bytes(hd[16..24].try_into().ok()?)).ok()?;
        first.checked_add(sectors)?;
        if !path.is_empty()
            || number == 0
            || first == 0
            || sectors < 65536
            || !matches!(hd[40], 1 | 2)
        {
            return None;
        }
        Some(Self {
            pci: (pci[5], pci[4]),
            port,
            first,
            sectors,
        })
    }
}

/// USB endpoint pair. One successful transfer returns its exact byte count.
pub trait Bulk {
    /// Send to the device's bulk OUT endpoint.
    fn send(&mut self, bytes: &[u8]) -> Result<usize, &'static str>;
    /// Receive from the device's bulk IN endpoint.
    fn recv(&mut self, bytes: &mut [u8]) -> Result<usize, &'static str>;
    /// Start or poll a write or flush status transfer. Return true only
    /// after receiving exactly one full CSW. Never retain the borrowed bytes.
    fn poll_status(&mut self, bytes: &mut [u8; 13]) -> Result<bool, &'static str>;
}

enum Phase<'a> {
    None,
    In(&'a mut [u8]),
    Out(&'a [u8]),
}
/// A BOT connection to a block device with 512-byte logical sectors.
pub struct Disk<B> {
    bulk: B,
    tag: u32,
    sectors: u32,
    online: bool,
    pending: bool,
}

impl<B: Bulk> Disk<B> {
    fn start(&mut self, cdb: &[u8], phase: Phase<'_>) -> Result<(), &'static str> {
        if !self.online {
            return Err("BOT offline");
        }
        // A short transfer, mismatched reply or phase error poisons the
        // entire session. Never send the tail to a newly connected device.
        self.online = false;
        let (size, input) = match &phase {
            Phase::None => (0, false),
            Phase::In(b) => (b.len(), true),
            Phase::Out(b) => (b.len(), false),
        };
        self.tag = self.tag.wrapping_add(1);
        let mut cbw = [0u8; 31];
        cbw[..4].copy_from_slice(b"USBC");
        cbw[4..8].copy_from_slice(&self.tag.to_le_bytes());
        cbw[8..12].copy_from_slice(&(size as u32).to_le_bytes());
        cbw[12] = if input { 128 } else { 0 };
        cbw[14] = cdb.len() as u8;
        cbw[15..15 + cdb.len()].copy_from_slice(cdb);
        if self.bulk.send(&cbw)? != 31 {
            return Err("short CBW");
        }
        let actual = match phase {
            Phase::None => 0,
            Phase::In(b) => self.bulk.recv(b)?,
            Phase::Out(b) => self.bulk.send(b)?,
        };
        if actual != size {
            return Err("short USB data");
        }
        Ok(())
    }

    fn command(&mut self, cdb: &[u8], phase: Phase<'_>) -> Result<bool, &'static str> {
        self.start(cdb, phase)?;
        let mut csw = [0; 13];
        if self.bulk.recv(&mut csw)? != 13 {
            return Err("short CSW");
        }
        self.complete(csw)
    }

    fn complete(&mut self, csw: [u8; 13]) -> Result<bool, &'static str> {
        if &csw[..4] != b"USBS"
            || csw[4..8] != self.tag.to_le_bytes()
            || csw[12] > 1
            || (csw[12] == 0 && csw[8..12] != [0; 4])
        {
            return Err("bad CSW");
        }
        self.online = true;
        Ok(csw[12] == 0)
    }

    /// Open only a ready direct-access SCSI device, with LUN zero and a
    /// capacity expressible with READ CAPACITY(10). Clear power-on attention.
    pub fn open(bulk: B) -> Result<Self, &'static str> {
        let mut disk = Self {
            bulk,
            tag: 0,
            sectors: 0,
            online: true,
            pending: false,
        };
        let mut id = [0; 36];
        if !disk.command(&[0x12, 0, 0, 0, 36, 0], Phase::In(&mut id))? || id[0] != 0 {
            return Err("not a direct access disk");
        }
        let mut ready = false;
        for _ in 0..6 {
            if disk.command(&[0; 6], Phase::None)? {
                ready = true;
                break;
            }
            disk.command(&[3, 0, 0, 0, 18, 0], Phase::In(&mut [0; 18]))?;
        }
        if !ready {
            return Err("USB not ready");
        }
        let mut cap = [0; 8];
        if !disk.command(&[0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0], Phase::In(&mut cap))?
            || cap[4..] != 512u32.to_be_bytes()
        {
            return Err("unsupported USB sector size");
        }
        disk.sectors = u32::from_be_bytes(cap[..4].try_into().unwrap())
            .checked_add(1)
            .ok_or("large USB")?;
        Ok(disk)
    }

    /// Logical capacity in sectors.
    pub fn capacity(&self) -> u32 {
        self.sectors
    }

    fn blocks(&mut self, lba: u32, size: usize, phase: Phase<'_>) -> Result<(), &'static str> {
        let blocks = (size / 512) as u32;
        if size == 0
            || size > 65536
            || size % 512 != 0
            || lba.checked_add(blocks).is_none_or(|end| end > self.sectors)
        {
            return Err("USB out of range");
        }
        let mut c = [0; 10];
        c[0] = if matches!(phase, Phase::Out(_)) {
            0x2a
        } else {
            0x28
        };
        c[2..6].copy_from_slice(&lba.to_be_bytes());
        c[7..9].copy_from_slice(&(blocks as u16).to_be_bytes());
        if matches!(phase, Phase::Out(_)) {
            self.start(&c, phase)?;
            self.pending = true;
            Ok(())
        } else if self.command(&c, phase)? {
            Ok(())
        } else {
            self.online = false;
            Err("USB block I/O failed")
        }
    }

    /// Read up to 128 complete sectors.
    pub fn read(&mut self, lba: u32, dst: &mut [u8]) -> Result<(), &'static str> {
        self.blocks(lba, dst.len(), Phase::In(dst))
    }
    /// Submit up to 128 sectors of a verified extent. Finish with [Self::poll_complete].
    pub fn start_write(&mut self, lba: u32, src: &[u8]) -> Result<(), &'static str> {
        self.blocks(lba, src.len(), Phase::Out(src))
    }
    /// Start a cache barrier. Finish with [Self::poll_complete].
    pub fn start_flush(&mut self) -> Result<(), &'static str> {
        self.start(&[0x35, 0, 0, 0, 0, 0, 0, 0, 0, 0], Phase::None)?;
        self.pending = true;
        Ok(())
    }

    /// Consume exactly one matching status. While pending the offline flag
    /// prevents other requests from overtaking the device's reply.
    pub fn poll_complete(&mut self) -> Result<bool, &'static str> {
        if !core::mem::take(&mut self.pending) {
            return Err("no pending USB command");
        }
        let mut csw = [0; 13];
        if !self.bulk.poll_status(&mut csw)? {
            self.pending = true;
            return Ok(false);
        }
        if !self.complete(csw)? {
            self.online = false;
            return Err("USB write or flush failed");
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_only_firmware_usb_partition() {
        let mut p = [0u8; 70];
        p[..8].copy_from_slice(&[2, 1, 12, 0, 0xd0, 0x41, 3, 0x0a]);
        p[12..24].copy_from_slice(&[1, 1, 6, 0, 0, 5, 3, 5, 6, 0, 2, 0]);
        p[24..29].copy_from_slice(&[4, 1, 42, 0, 1]);
        p[33] = 8;
        p[42] = 2;
        p[64] = 2;
        p[66..].copy_from_slice(&[127, 255, 4, 0]);
        assert_eq!(
            BootDevice::parse(&p),
            Some(BootDevice {
                pci: (5, 0),
                port: 2,
                first: 2048,
                sectors: 131072
            })
        );
        for n in 0..p.len() {
            assert_eq!(BootDevice::parse(&p[..n]), None);
        }
        for pos in [0, 4, 8, 12, 19, 24, 28, 33, 42, 64, 66, 67] {
            let mut bad = p;
            bad[pos] ^= 0x80;
            if pos != 28 && pos != 33 && pos != 42 {
                assert!(BootDevice::parse(&bad).is_none());
            }
        }
        p[19] = 18;
        assert_eq!(BootDevice::parse(&p), None);
    }
    struct Mock {
        tag: [u8; 4],
        op: u8,
        bad: bool,
        delayed: bool,
    }
    impl Bulk for Mock {
        fn send(&mut self, bytes: &[u8]) -> Result<usize, &'static str> {
            if bytes.len() == 31 {
                assert_eq!(&bytes[..4], b"USBC");
                self.tag.copy_from_slice(&bytes[4..8]);
                self.op = bytes[15];
                if self.op == 0x2a {
                    assert_eq!(bytes[12], 0);
                    assert_eq!(&bytes[17..21], &513u32.to_be_bytes());
                    assert_eq!(bytes[23], 2);
                }
            }
            Ok(bytes.len())
        }
        fn poll_status(&mut self, b: &mut [u8; 13]) -> Result<bool, &'static str> {
            if core::mem::take(&mut self.delayed) {
                return Ok(false);
            }
            self.recv(b).map(|n| n == 13)
        }
        fn recv(&mut self, b: &mut [u8]) -> Result<usize, &'static str> {
            match b.len() {
                13 => {
                    b[..4].copy_from_slice(b"USBS");
                    b[4..8].copy_from_slice(&self.tag);
                    if self.bad {
                        b[4] ^= 1;
                    }
                }
                8 => {
                    b[..4].copy_from_slice(&2047u32.to_be_bytes());
                    b[4..].copy_from_slice(&512u32.to_be_bytes());
                }
                _ => {}
            }
            Ok(b.len())
        }
    }
    #[test]
    fn bounds_tags_and_failure_stop() {
        let mut d = Disk::open(Mock {
            tag: [0; 4],
            op: 0,
            bad: false,
            delayed: false,
        })
        .unwrap();
        assert_eq!(d.capacity(), 2048);
        assert!(d.read(2047, &mut [0; 1024]).is_err());
        d.start_write(513, &[1; 1024]).unwrap();
        assert!(d.poll_complete().unwrap());
        d.start_flush().unwrap();
        assert!(d.poll_complete().unwrap());
        d.bulk.bad = true;
        assert!(d.read(0, &mut [0; 512]).is_err());
        assert!(d.start_flush().is_err());
    }

    #[test]
    fn delayed_status_serializes_writes_and_a_wrong_tag_poison_is_permanent() {
        let mut d = Disk::open(Mock {
            tag: [0; 4],
            op: 0,
            bad: false,
            delayed: true,
        })
        .unwrap();
        d.start_write(513, &[1; 1024]).unwrap();
        let tag = d.tag;
        assert!(!d.poll_complete().unwrap());
        assert!(d.start_flush().is_err());
        assert!(d.read(0, &mut [0; 512]).is_err());
        assert_eq!(d.tag, tag);
        assert!(d.poll_complete().unwrap());
        assert!(d.poll_complete().is_err());
        d.start_flush().unwrap();
        d.bulk.bad = true;
        assert!(d.poll_complete().is_err());
        d.bulk.bad = false;
        assert!(d.poll_complete().is_err());
        assert!(d.start_flush().is_err());
    }
}
