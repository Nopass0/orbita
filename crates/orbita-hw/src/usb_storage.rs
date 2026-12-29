//! USB Bulk-Only Transport for a single direct-access LUN. No partition
//! discovery or writes are attempted by the transport itself.
use crate::PciAddress;
use core::convert::TryInto;

// Bound the saved pre-ExitBootServices path without a heap allocation.
const MAX_BRIDGES: usize = 8;

/// USB connection that UEFI actually used to load the image.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct BootDevice {
    /// Device and function of the final USB host controller.
    pub pci: (u8, u8),
    bridges: [(u8, u8); MAX_BRIDGES],
    bridge_count: u8,
    /// USB interface named by the firmware's USB messaging node.
    pub interface: u8,
    /// Zero-based USB port from the firmware path.
    pub port: u8,
    /// Start of the EFI partition, in 512-byte sectors.
    pub first: u32,
    /// EFI partition capacity.
    pub sectors: u32,
}

impl BootDevice {
    /// Accept ACPI root → PCI bridges → xHCI → USB → partition → End.
    /// Reject USB hubs and multi-instance paths. The caller must resolve the
    /// PCI chain using [Self::controller] before opening a storage endpoint.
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
        let mut bridges = [(0, 0); MAX_BRIDGES];
        let mut bridge_count = 0;
        let pci = loop {
            let pci = node(&mut path, 1, 1, 6)?;
            if pci[4] > 7 || pci[5] > 31 {
                return None;
            }
            let function = (pci[5], pci[4]);
            if !path.starts_with(&[1, 1]) {
                break function;
            }
            *bridges.get_mut(bridge_count)? = function;
            bridge_count += 1;
        };
        let usb = node(&mut path, 3, 5, 6)?;
        let port = usb[4];
        port.checked_add(1)?;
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
            pci,
            bridges,
            bridge_count: bridge_count as u8,
            interface: usb[5],
            port,
            first,
            sectors,
        })
    }

    /// Number of PCI bridges preceding the xHCI controller in the UEFI path.
    pub fn bridge_count(&self) -> usize {
        self.bridge_count as usize
    }

    /// Walk the firmware's PCI path using read-only PCI configuration dwords.
    /// Each bridge must have a normal type-1 header, own the expected primary
    /// bus, and route an increasing secondary bus within its parent's window.
    /// The final node must be an xHCI endpoint, including on a direct path.
    pub fn controller(&self, mut read: impl FnMut(PciAddress, u8) -> u32) -> Option<PciAddress> {
        let mut bus = 0;
        let mut ceiling = u8::MAX;
        for &(device, function) in &self.bridges[..self.bridge_count()] {
            let bridge = PciAddress {
                segment: 0,
                bus,
                device,
                function,
            };
            if matches!(read(bridge, 0) as u16, 0 | 0xffff)
                || read(bridge, 8) >> 16 != 0x0604
                || (read(bridge, 0x0c) >> 16) & 0x7f != 1
            {
                return None;
            }
            let [primary, secondary, subordinate, _] = read(bridge, 0x18).to_le_bytes();
            if primary != bus
                || secondary <= bus
                || secondary > subordinate
                || subordinate > ceiling
            {
                return None;
            }
            bus = secondary;
            ceiling = subordinate;
        }
        let address = PciAddress {
            segment: 0,
            bus,
            device: self.pci.0,
            function: self.pci.1,
        };
        if matches!(read(address, 0) as u16, 0 | 0xffff)
            || read(address, 8) >> 8 != 0x0c0330
            || (read(address, 0x0c) >> 16) & 0x7f != 0
        {
            return None;
        }
        Some(address)
    }

    /// Require an exact controller, one-based xHCI root port and BOT interface.
    pub fn matches_storage(
        &self,
        resolved: PciAddress,
        actual: PciAddress,
        root_port: u8,
        interface: u8,
    ) -> bool {
        actual == resolved
            && root_port.checked_sub(1) == Some(self.port)
            && interface == self.interface
    }
}

/// USB endpoint pair. One successful transfer returns its exact byte count.
pub trait Bulk {
    /// Send to the device's bulk OUT endpoint.
    fn send(&mut self, bytes: &[u8]) -> Result<usize, &'static str>;
    /// Receive from the device's bulk IN endpoint.
    fn recv(&mut self, bytes: &mut [u8]) -> Result<usize, &'static str>;
    /// Receive a READ(10) data stage. A DMA endpoint can run bounded,
    /// device-independent work once after submission, before polling.
    /// Skipping the work leaves the transfer semantics unchanged.
    fn recv_with_work(
        &mut self,
        bytes: &mut [u8],
        _work: &mut dyn FnMut(),
    ) -> Result<usize, &'static str> {
        self.recv(bytes)
    }
    /// Accept one complete WRITE(10) or SYNCHRONIZE CACHE command. The
    /// transport may queue it after copying all referenced bytes. Polling
    /// must advance the stages strictly in order and expose a CSW only on
    /// successful transport completion. Synchronous transports may use
    /// the default implementation.
    fn start_out(&mut self, cbw: &[u8; 31], data: &[u8]) -> Result<(), &'static str> {
        if self.send(cbw)? != cbw.len() {
            return Err("short CBW");
        }
        if !data.is_empty() && self.send(data)? != data.len() {
            return Err("short USB data");
        }
        Ok(())
    }
    /// Start or poll a write or flush status transfer. Return true only
    /// after receiving exactly one full CSW. Never retain the borrowed bytes.
    fn poll_status(&mut self, bytes: &mut [u8; 13]) -> Result<bool, &'static str>;
}

/// A BOT endpoint pair that can retain a READ(10) data stage until its
/// status arrives in separate storage.
pub trait ReadBulk: Bulk {
    /// Receive the data stage and then the CSW. Run `work` at most once
    /// during the data stage. Only after both transfers have completed,
    /// lend their exact bytes to the disk's status checker under the same
    /// exclusive access. Neither slice may outlive this call. Transport
    /// errors must be returned before invoking `finish`.
    fn recv_read<T>(
        &mut self,
        size: usize,
        work: &mut dyn FnMut(),
        finish: impl FnOnce(&[u8], &[u8]) -> T,
    ) -> Result<T, &'static str>;
}

enum Phase<'a> {
    None,
    In(&'a mut [u8]),
    Read(&'a mut [u8], &'a mut dyn FnMut()),
    Stream(usize),
    Out(&'a [u8]),
}
#[cfg(any(feature = "protected-usb", feature = "test-source-desktop-usb"))]
mod fixed;
#[cfg(any(feature = "protected-usb", feature = "test-source-desktop-usb"))]
pub use fixed::ReadOnlyDisk;
#[cfg(feature = "protected-csw")]
pub use fixed::csw::{ReadStages, StatusBulk};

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
            Phase::In(b) | Phase::Read(b, _) => (b.len(), true),
            Phase::Stream(size) => (*size, true),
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
        let incoming = match phase {
            Phase::Out(bytes) => return self.bulk.start_out(&cbw, bytes),
            Phase::In(bytes) => Some((bytes, None)),
            Phase::Read(bytes, work) => Some((bytes, Some(work))),
            Phase::None | Phase::Stream(_) => None,
        };
        if self.bulk.send(&cbw)? != 31 {
            return Err("short CBW");
        }
        if let Some((bytes, work)) = incoming {
            let received = match work {
                Some(work) => self.bulk.recv_with_work(bytes, work)?,
                None => self.bulk.recv(bytes)?,
            };
            if received != size {
                return Err("short USB data");
            }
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
        let success = Self::status(self.tag, &csw)?;
        self.online = true;
        Ok(success)
    }

    fn status(tag: u32, csw: &[u8]) -> Result<bool, &'static str> {
        if csw.len() != 13 {
            return Err("short CSW");
        }
        if &csw[..4] != b"USBS"
            || csw[4..8] != tag.to_le_bytes()
            || csw[12] > 1
            || (csw[12] == 0 && csw[8..12] != [0; 4])
        {
            return Err("bad CSW");
        }
        Ok(csw[12] == 0)
    }

    /// Open only a ready direct-access SCSI device, with LUN zero and a
    /// capacity expressible with READ CAPACITY(10). Clear power-on attention.
    pub fn open(bulk: B) -> Result<Self, &'static str> {
        Self::identify(bulk).map(|(disk, _)| disk)
    }

    fn identify(bulk: B) -> Result<(Self, [u8; 36]), &'static str> {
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
        Ok((disk, id))
    }

    /// Logical capacity in sectors.
    pub fn capacity(&self) -> u32 {
        self.sectors
    }

    fn block_cdb(&self, lba: u32, size: usize, write: bool) -> Result<[u8; 10], &'static str> {
        let blocks = (size / 512) as u32;
        if size == 0
            || size > 65536
            || size % 512 != 0
            || lba.checked_add(blocks).is_none_or(|end| end > self.sectors)
        {
            return Err("USB out of range");
        }
        let mut c = [0; 10];
        c[0] = if write { 0x2a } else { 0x28 };
        c[2..6].copy_from_slice(&lba.to_be_bytes());
        c[7..9].copy_from_slice(&(blocks as u16).to_be_bytes());
        Ok(c)
    }

    fn blocks(&mut self, lba: u32, size: usize, phase: Phase<'_>) -> Result<(), &'static str> {
        let write = matches!(phase, Phase::Out(_));
        let c = self.block_cdb(lba, size, write)?;
        if write {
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
    /// Same bounds, tag and status checks as [Self::read]. The callback
    /// may run during the data transfer, even on an ultimately failed read.
    /// It must not access the USB stack or the destination.
    pub fn read_with_work(
        &mut self,
        lba: u32,
        dst: &mut [u8],
        work: &mut dyn FnMut(),
    ) -> Result<(), &'static str> {
        self.blocks(lba, dst.len(), Phase::Read(dst, work))
    }

    /// Read one complete request of up to 128 sectors. The optional work
    /// must be device-independent, as for [Self::read_with_work]. The
    /// consumer runs synchronously only after an exact transfer and a
    /// matching successful CSW. It must not re-enter the USB stack.
    pub fn read_stream(
        &mut self,
        lba: u32,
        size: usize,
        work: &mut dyn FnMut(),
        receive: &mut dyn FnMut(&[u8]) -> bool,
    ) -> Result<(), &'static str>
    where
        B: ReadBulk,
    {
        let cdb = self.block_cdb(lba, size, false)?;
        self.start(&cdb, Phase::Stream(size))?;
        let tag = self.tag;
        let accepted = self.bulk.recv_read(size, work, |bytes, csw| {
            if bytes.len() != size {
                return Err("short USB data");
            }
            if !Self::status(tag, csw)? {
                return Err("USB block I/O failed");
            }
            Ok(receive(bytes))
        })??;
        // A consumer rejection after a valid CSW is a local failure.
        // Every transport or command error above leaves the disk offline.
        self.online = true;
        accepted.then_some(()).ok_or("USB read rejected")
    }

    /// Submit up to 128 sectors of a verified extent. Finish with [Self::poll_complete].
    pub fn start_write(&mut self, lba: u32, src: &[u8]) -> Result<(), &'static str> {
        self.blocks(lba, src.len(), Phase::Out(src))
    }
    /// Start a cache barrier. Finish with [Self::poll_complete].
    pub fn start_flush(&mut self) -> Result<(), &'static str> {
        self.start(&[0x35, 0, 0, 0, 0, 0, 0, 0, 0, 0], Phase::Out(&[]))?;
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
                bridges: [(0, 0); MAX_BRIDGES],
                bridge_count: 0,
                interface: 0,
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
    fn path_with_bridges(n: usize) -> alloc::vec::Vec<u8> {
        let mut p = alloc::vec![2, 1, 12, 0, 0xd0, 0x41, 8, 0x0a, 0, 0, 0, 0];
        for device in 0..n {
            p.extend_from_slice(&[1, 1, 6, 0, 0, device as u8 + 1]);
        }
        p.extend_from_slice(&[1, 1, 6, 0, 2, 5, 3, 5, 6, 0, 2, 4]);
        let mut hd = [0u8; 42];
        hd[..5].copy_from_slice(&[4, 1, 42, 0, 1]);
        hd[9] = 8;
        hd[18] = 2;
        hd[40] = 1;
        p.extend_from_slice(&hd);
        p.extend_from_slice(&[127, 255, 4, 0]);
        p
    }

    fn pci(address: PciAddress, offset: u8) -> u32 {
        assert_eq!(address.segment, 0);
        let id = (address.bus, address.device, address.function);
        match (id, offset) {
            ((0, 1, 0) | (3, 2, 0), 0) => 0x1234_8086,
            ((0, 1, 0) | (3, 2, 0), 8) => 0x0604_0001,
            ((0, 1, 0) | (3, 2, 0), 0x0c) => 0x0081_0000,
            ((0, 1, 0), 0x18) => 0x0009_0300,
            ((3, 2, 0), 0x18) => 0x0008_0703,
            ((0 | 3 | 7, 5, 2), 0) => 0x000d_1b36,
            ((0 | 3 | 7, 5, 2), 8) => 0x0c03_3000,
            ((0 | 3 | 7, 5, 2), 0x0c) => 0x0080_0000,
            _ => u32::MAX,
        }
    }

    #[test]
    fn resolves_the_entire_bridge_path_and_checks_the_usb_interface() {
        for (depth, bus) in [(0, 0), (1, 3), (2, 7)] {
            let boot = BootDevice::parse(&path_with_bridges(depth)).unwrap();
            let endpoint = PciAddress {
                segment: 0,
                bus,
                device: 5,
                function: 2,
            };
            assert_eq!(boot.bridge_count(), depth);
            assert_eq!(boot.controller(pci), Some(endpoint));
            assert!(boot.matches_storage(endpoint, endpoint, 3, 4));
            for other in [
                PciAddress {
                    segment: 1,
                    ..endpoint
                },
                PciAddress {
                    bus: bus + 1,
                    ..endpoint
                },
                PciAddress {
                    device: 6,
                    ..endpoint
                },
                PciAddress {
                    function: 0,
                    ..endpoint
                },
            ] {
                assert!(!boot.matches_storage(endpoint, other, 3, 4));
            }
            assert!(!boot.matches_storage(endpoint, endpoint, 0, 4));
            assert!(!boot.matches_storage(endpoint, endpoint, 4, 4));
            assert!(!boot.matches_storage(endpoint, endpoint, 3, 0));
        }
    }

    #[test]
    fn rejects_gaps_cycles_invalid_windows_or_a_non_xhci_endpoint() {
        let boot = BootDevice::parse(&path_with_bridges(2)).unwrap();
        for (bus, offset, replacement) in [
            (0, 0, 0xffff_ffff),
            (0, 8, 0x0106_0100),
            (0, 0x0c, 0),
            (0, 0x18, 0x0009_0000),
            (0, 0x18, 0x0002_0300),
            (3, 0x18, 0x0008_0700),
            (3, 0x18, 0x0009_0303),
            (3, 0x18, 0x000a_0703),
            (3, 0x18, 0x0008_0203),
            (7, 0, 0),
            (7, 8, 0x0c03_2000),
            (7, 0x0c, 0x0001_0000),
        ] {
            let result = boot.controller(|addr, reg| {
                if (addr.bus, reg) == (bus, offset) {
                    replacement
                } else {
                    pci(addr, reg)
                }
            });
            assert_eq!(
                result, None,
                "bus={bus} register={offset:x} value={replacement:x}"
            );
        }
    }

    #[test]
    fn bounded_firmware_path_never_accepts_hubs_bad_slots_or_extra_instances() {
        assert!(BootDevice::parse(&path_with_bridges(MAX_BRIDGES)).is_some());
        assert!(BootDevice::parse(&path_with_bridges(MAX_BRIDGES + 1)).is_none());
        let p = path_with_bridges(2);
        for (pos, value) in [(8, 1), (14, 8), (16, 8), (23, 32), (28, 9), (34, 255)] {
            let mut invalid = p.clone();
            invalid[pos] = value;
            assert!(BootDevice::parse(&invalid).is_none());
        }
        let mut hub = p.clone();
        hub.splice(36..36, [3, 5, 6, 0, 1, 0]);
        assert!(BootDevice::parse(&hub).is_none());
        let mut extra = p.clone();
        extra.extend_from_slice(&p);
        assert!(BootDevice::parse(&extra).is_none());
        for n in 0..p.len() {
            assert!(BootDevice::parse(&p[..n]).is_none());
        }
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
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Fault {
        None,
        Command,
        Data,
        ExtraData,
        Disconnect,
        ShortCsw,
        ExtraCsw,
        Signature,
        Tag,
        Residue,
        Status,
        Phase,
    }

    struct ReadEndpoint<'a> {
        inner: Mock,
        stage: &'a core::cell::Cell<u8>,
        fault: Fault,
        size: usize,
    }

    impl Bulk for ReadEndpoint<'_> {
        fn send(&mut self, bytes: &[u8]) -> Result<usize, &'static str> {
            let n = self.inner.send(bytes)?;
            if self.inner.op == 0x28 {
                assert_eq!(self.stage.replace(1), 0);
                let sectors = (self.size / 512) as u16;
                assert_eq!(bytes[8..12], (self.size as u32).to_le_bytes());
                assert_eq!(bytes[12], 128);
                assert_eq!(bytes[17..21], (2048 - u32::from(sectors)).to_be_bytes());
                assert_eq!(bytes[22..24], sectors.to_be_bytes());
                if self.fault == Fault::Command {
                    return Ok(n - 1);
                }
            }
            Ok(n)
        }

        fn recv_with_work(
            &mut self,
            bytes: &mut [u8],
            work: &mut dyn FnMut(),
        ) -> Result<usize, &'static str> {
            assert_eq!(self.inner.op, 0x28);
            assert_eq!(bytes.len(), self.size);
            assert_eq!(self.stage.replace(2), 1);
            work();
            assert_eq!(self.stage.replace(4), 3);
            bytes.fill(0x71);
            Ok(bytes.len() - usize::from(self.fault == Fault::Data))
        }

        fn recv(&mut self, bytes: &mut [u8]) -> Result<usize, &'static str> {
            let n = self.inner.recv(bytes)?;
            if self.inner.op == 0x28 {
                assert_eq!(n, 13);
                assert_eq!(self.stage.replace(5), 4);
                match self.fault {
                    Fault::Disconnect => return Err("storage changed"),
                    Fault::ShortCsw => return Ok(12),
                    Fault::Signature => bytes[0] ^= 1,
                    Fault::Tag => bytes[4] ^= 1,
                    Fault::Residue => bytes[8] = 1,
                    Fault::Status => bytes[12] = 1,
                    Fault::Phase => bytes[12] = 2,
                    _ => {}
                }
            }
            Ok(n)
        }

        fn poll_status(&mut self, _: &mut [u8; 13]) -> Result<bool, &'static str> {
            panic!("write on read-only endpoint")
        }
    }

    impl ReadBulk for ReadEndpoint<'_> {
        fn recv_read<T>(
            &mut self,
            size: usize,
            work: &mut dyn FnMut(),
            finish: impl FnOnce(&[u8], &[u8]) -> T,
        ) -> Result<T, &'static str> {
            let mut data = alloc::vec![0; size + 1];
            let mut csw = [0; 14];
            let n = self.recv_with_work(&mut data[..size], work)?;
            let status = self.recv(&mut csw[..13])?;
            // Even a transport that passes the wrong slice lengths must
            // never get a partial packet through the disk's status check.
            let n = n + usize::from(self.fault == Fault::ExtraData);
            let status = status + usize::from(self.fault == Fault::ExtraCsw);
            Ok(finish(&data[..n], &csw[..status]))
        }
    }

    fn read_disk(
        stage: &core::cell::Cell<u8>,
        size: usize,
        fault: Fault,
    ) -> Disk<ReadEndpoint<'_>> {
        Disk::open(ReadEndpoint {
            inner: Mock {
                tag: [0; 4],
                op: 0,
                bad: false,
                delayed: false,
            },
            stage,
            fault,
            size,
        })
        .unwrap()
    }

    #[test]
    fn usb_stream_never_delivers_before_an_exact_read_and_a_matching_successful_csw() {
        for fault in [
            Fault::None,
            Fault::Command,
            Fault::Data,
            Fault::ExtraData,
            Fault::Disconnect,
            Fault::ShortCsw,
            Fault::ExtraCsw,
            Fault::Signature,
            Fault::Tag,
            Fault::Residue,
            Fault::Status,
            Fault::Phase,
        ] {
            let stage = core::cell::Cell::new(0);
            let mut disk = read_disk(&stage, 65536, fault);
            let result = disk.read_stream(
                1920,
                65536,
                &mut || assert_eq!(stage.replace(3), 2),
                &mut |bytes| {
                    assert_eq!(stage.replace(6), 5);
                    assert_eq!(bytes.len(), 65536);
                    assert!(bytes.iter().all(|&b| b == 0x71));
                    true
                },
            );
            if fault == Fault::None {
                assert_eq!(result, Ok(()));
                assert_eq!(stage.get(), 6);
            } else {
                assert!(result.is_err());
                assert_eq!(stage.get(), if fault == Fault::Command { 1 } else { 5 });
                assert_eq!(disk.read(0, &mut [0; 512]), Err("BOT offline"));
                assert_eq!(
                    disk.read_stream(0, 512, &mut || panic!(), &mut |_| panic!()),
                    Err("BOT offline")
                );
            }
        }
    }

    #[test]
    fn usb_stream_checks_bounds_pending_commands_and_exact_tail_without_poisoning_on_rejection() {
        let stage = core::cell::Cell::new(0);
        let mut disk = read_disk(&stage, 512, Fault::None);
        for (lba, size) in [(0, 0), (0, 513), (0, 66048), (u32::MAX, 512), (1921, 65536)] {
            assert_eq!(
                disk.read_stream(lba, size, &mut || panic!(), &mut |_| panic!()),
                Err("USB out of range")
            );
        }
        assert_eq!(stage.get(), 0);
        for accept in [false, true] {
            let result = disk.read_stream(
                2047,
                512,
                &mut || assert_eq!(stage.replace(3), 2),
                &mut |bytes| {
                    assert_eq!(stage.replace(0), 5);
                    assert_eq!(bytes, &[0x71; 512]);
                    accept
                },
            );
            assert_eq!(result.is_ok(), accept);
        }
        disk.start_flush().unwrap();
        assert_eq!(
            disk.read_stream(0, 512, &mut || panic!(), &mut |_| panic!()),
            Err("BOT offline")
        );
    }

    #[test]
    fn work_only_runs_during_read_data_and_cannot_bypass_bot_failures() {
        for fault in [
            Fault::None,
            Fault::Command,
            Fault::Data,
            Fault::Tag,
            Fault::Residue,
            Fault::Status,
        ] {
            let stage = core::cell::Cell::new(0);
            let mut disk = read_disk(&stage, 65536, fault);
            let mut bytes = alloc::vec![0; 65536];
            assert!(
                disk.read_with_work(1921, &mut bytes, &mut || panic!())
                    .is_err()
            );
            assert_eq!(stage.get(), 0);
            let result = disk.read_with_work(1920, &mut bytes, &mut || {
                assert_eq!(stage.replace(3), 2);
            });
            let expected = match fault {
                Fault::Command => 1,
                Fault::Data => 4,
                _ => 5,
            };
            assert_eq!(stage.get(), expected);
            assert_eq!(result.is_ok(), fault == Fault::None);
            if result.is_ok() {
                assert!(bytes.iter().all(|&b| b == 0x71));
            } else {
                assert_eq!(disk.read(0, &mut bytes), Err("BOT offline"));
            }
        }
    }

    #[test]
    fn synchronous_endpoint_can_skip_work_and_respects_pending_writes() {
        let mut disk = Disk::open(Mock {
            tag: [0; 4],
            op: 0,
            bad: false,
            delayed: false,
        })
        .unwrap();
        let mut sector = [0; 512];
        disk.start_flush().unwrap();
        assert_eq!(
            disk.read_with_work(0, &mut sector, &mut || panic!()),
            Err("BOT offline")
        );
        assert!(disk.poll_complete().unwrap());
        disk.read_with_work(0, &mut sector, &mut || panic!())
            .unwrap();
    }

    struct Deferred {
        inner: Mock,
        queued: alloc::vec::Vec<usize>,
        unplugged: bool,
    }

    impl Bulk for Deferred {
        fn send(&mut self, bytes: &[u8]) -> Result<usize, &'static str> {
            assert_eq!(bytes.len(), 31);
            assert!(!matches!(bytes[15], 0x2a | 0x35), "synchronous write");
            self.inner.send(bytes)
        }

        fn recv(&mut self, bytes: &mut [u8]) -> Result<usize, &'static str> {
            self.inner.recv(bytes)
        }

        fn start_out(&mut self, cbw: &[u8; 31], data: &[u8]) -> Result<(), &'static str> {
            assert_eq!(
                u32::from_le_bytes(cbw[8..12].try_into().unwrap()) as usize,
                data.len()
            );
            assert_eq!(cbw[15], if data.is_empty() { 0x35 } else { 0x2a });
            self.queued.push(data.len());
            self.inner.send(cbw)?;
            Ok(())
        }

        fn poll_status(&mut self, bytes: &mut [u8; 13]) -> Result<bool, &'static str> {
            if self.unplugged {
                return Err("unplugged");
            }
            self.inner.poll_status(bytes)
        }
    }

    #[test]
    fn queued_body_and_barrier_are_submitted_once_and_unplug_is_terminal() {
        let mut d = Disk::open(Deferred {
            inner: Mock {
                tag: [0; 4],
                op: 0,
                bad: false,
                delayed: true,
            },
            queued: alloc::vec::Vec::new(),
            unplugged: false,
        })
        .unwrap();
        d.start_write(513, &[7; 1024]).unwrap();
        assert!(!d.poll_complete().unwrap());
        assert!(d.start_flush().is_err());
        assert!(d.poll_complete().unwrap());
        d.start_flush().unwrap();
        d.bulk.unplugged = true;
        assert_eq!(d.poll_complete(), Err("unplugged"));
        d.bulk.unplugged = false;
        assert!(d.poll_complete().is_err());
        assert!(d.start_write(513, &[3; 1024]).is_err());
        assert_eq!(d.bulk.queued, [1024, 0]);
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
