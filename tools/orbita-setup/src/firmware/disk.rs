//! No platform storage drivers in the picker. Read metadata through borrowed
//! UEFI handles. Never disconnect a firmware driver or open an arbitrary path.
use super::*;
use crate::ahci::Controller;
use orbita_fs::diskfs::SectorDevice;
use orbita_setup::{
    Volume,
    install::{Device, Target},
};
use uefi::{
    Handle,
    boot::ScopedProtocol,
    proto::{device_path::DevicePath, media::block::BlockIO},
};

const CHUNK: usize = 512 * 1024;
const MAX_ALIGN: usize = 64 * 1024;

fn open(
    handle: Handle,
    check_controller: bool,
) -> Option<(ScopedProtocol<BlockIO>, Target, usize)> {
    // SAFETY: the event loop is single-threaded and runs entirely before
    // ExitBootServices. No mutable protocol reference escapes the call site.
    let path = unsafe { borrow::<DevicePath>(handle) }?;
    // SAFETY: short-lived synchronous access, as for the path above.
    let io = unsafe { borrow::<BlockIO>(handle) }?;
    let m = io.media();
    let alignment = (m.io_align() as usize).max(1);
    if !m.is_media_present()
        || m.is_logical_partition()
        || m.is_read_only()
        || m.is_removable_media()
        || m.block_size() != 512
        || !alignment.is_power_of_two()
        || alignment > MAX_ALIGN
    {
        return None;
    }
    let id = Target::direct(
        handle.as_ptr() as usize,
        m.media_id(),
        path.as_bytes(),
        m.last_block().checked_add(1)?,
    )?;
    if check_controller {
        // Some BlockIO handles already existed before connect_controller.
        // A SATA path alone cannot tell AHCI from a firmware RAID driver.
        let mut remaining: &DevicePath = &path;
        let parent = boot::locate_device_path::<PciIo>(&mut remaining).ok()?;
        if !sata_controller(parent)?.serves(id.sata, remaining.as_bytes()) {
            return None;
        }
    }
    Some((io, id, alignment))
}

#[repr(transparent)]
#[uefi::proto::unsafe_protocol("4cf5b200-68b8-4ca5-9eec-b23e3f50029a")]
struct PciIo(r_efi::protocols::pci_io::Protocol);

fn sata_controller(handle: Handle) -> Option<Controller> {
    // SAFETY: synchronous read-only access to PCI configuration space.
    // No interface reference survives this function.
    let mut io = unsafe { borrow::<PciIo>(handle) }?;
    let raw = &mut io.0;
    let (mut segment, mut bus, mut device, mut function) =
        (usize::MAX, usize::MAX, usize::MAX, usize::MAX);
    if (raw.get_location)(raw, &mut segment, &mut bus, &mut device, &mut function).is_error() {
        return None;
    }
    Controller::probe([segment, bus, device, function], || {
        let mut config = [0u32; 10];
        let read = raw.pci.read;
        if read(
            raw,
            r_efi::protocols::pci_io::WIDTH_UINT32,
            0,
            config.len(),
            config.as_mut_ptr().cast(),
        )
        .is_error()
        {
            return None;
        }
        Some(config)
    })
}

fn eligible(handle: Handle) -> Option<Target> {
    open(handle, true).map(|(_, target, _)| target)
}

pub(super) fn enumerate() -> Vec<Target> {
    // Fast-boot firmware may bind only the loader's USB controller. Ask
    // it to connect *only* direct AHCI controllers, never their partition
    // or filesystem children. This code is never reached in demo mode.
    for handle in boot::find_handles::<PciIo>()
        .unwrap_or_default()
        .into_iter()
        .filter(|h| sata_controller(*h).is_some())
    {
        let _result = boot::connect_controller(handle, None, None, false);
        trace!("AHCI connect {:?}", _result.map_err(|e| e.status()));
    }
    boot::find_handles::<BlockIO>()
        .unwrap_or_default()
        .into_iter()
        .filter_map(eligible)
        .collect()
}

pub(super) struct Disk {
    handle: Handle,
    target: Target,
    staging: Vec<u8>,
}
impl Disk {
    pub(super) fn bind(target: Target) -> Result<Self> {
        let handles = boot::find_handles::<BlockIO>().map_err(|_| Error::Changed)?;
        let handle = handles
            .into_iter()
            .find(|h| h.as_ptr() as usize == target.handle)
            .ok_or(Error::Changed)?;
        if eligible(handle) != Some(target) {
            return Err(Error::Changed);
        }
        Ok(Self {
            handle,
            target,
            staging: bytes(CHUNK + MAX_ALIGN)?,
        })
    }
    fn checked(&self) -> Result<(ScopedProtocol<BlockIO>, usize)> {
        let (io, id, alignment) = open(self.handle, false).ok_or(Error::Changed)?;
        if id != self.target {
            return Err(Error::Changed);
        }
        Ok((io, alignment))
    }
    fn transfer(
        &mut self,
        at: u32,
        len: usize,
        mut part: impl FnMut(&mut BlockIO, u32, u64, usize, &mut [u8]) -> bool,
    ) -> bool {
        if !len.is_multiple_of(512)
            || at > self.target.sectors
            || len / 512 > (self.target.sectors - at) as usize
        {
            return false;
        }
        for start in (0..len).step_by(CHUNK) {
            let Ok((mut io, alignment)) = self.checked() else {
                return false;
            };
            let skip = self.staging.as_ptr().align_offset(alignment);
            if skip >= MAX_ALIGN {
                return false;
            }
            let area = &mut self.staging[skip..skip + (len - start).min(CHUNK)];
            if !part(
                &mut io,
                self.target.generation,
                u64::from(at) + (start / 512) as u64,
                start,
                area,
            ) {
                return false;
            }
        }
        true
    }
}
impl Device for Disk {
    fn current(&self) -> Option<Target> {
        self.checked().ok().map(|_| self.target)
    }
    fn writable_target(&self) -> Option<Target> {
        eligible(self.handle)
    }
}
impl Volume for Disk {
    fn flush(&mut self) -> bool {
        self.checked()
            .is_ok_and(|(mut io, _)| io.flush_blocks().is_ok())
    }
}
impl SectorDevice for Disk {
    fn read_sector(&mut self, at: u32, out: &mut [u8; 512]) -> bool {
        self.read_sectors(at, out)
    }
    fn write_sector(&mut self, at: u32, data: &[u8; 512]) -> bool {
        self.write_sectors(at, data)
    }
    fn read_sectors(&mut self, at: u32, out: &mut [u8]) -> bool {
        self.transfer(at, out.len(), |io, id, lba, start, area| {
            if io.read_blocks(id, lba, area).is_err() {
                return false;
            }
            out[start..start + area.len()].copy_from_slice(area);
            true
        })
    }
    fn write_sectors(&mut self, at: u32, data: &[u8]) -> bool {
        self.transfer(at, data.len(), |io, id, lba, start, area| {
            area.copy_from_slice(&data[start..start + area.len()]);
            io.write_blocks(id, lba, area).is_ok()
        })
    }
}
