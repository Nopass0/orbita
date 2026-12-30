//! Exclusive read-only BOT transport for the selected boot generation.
//! Move the buses out of the inventory for synchronous USB transfers.
//! The controller, its DMA buffers and the endpoint rings stay together.
use super::{ACTIVE, Bus, Device, Host, Ordering, Result, USB, Vec};
use crate::live::session::readonly::retire;
use orbita_hw::{
    PciAddress,
    usb_storage::{BootDevice, Bulk},
};

#[cfg(feature = "desktop-usb-port")]
mod port;

/// Connected root-port disk IDs never repeat. Check the sticky connection
/// change bit even between periodic scans and immediately on controller loss.
pub(super) fn observe(bus: &Bus) {
    if bus
        .devices
        .iter()
        .any(|device| device.disk.is_some() && !device.attached(&bus.host))
    {
        retire();
    }
}

struct Lease(Vec<Bus>);

impl Lease {
    fn acquire() -> Result<Self> {
        let mut inventory = USB.try_lock().ok_or("USB inventory busy")?;
        if !ACTIVE.load(Ordering::Acquire) || inventory.disks != 1 || inventory.buses.is_empty() {
            return Err("USB needs one attached disk");
        }
        Ok(Self(core::mem::take(&mut inventory.buses)))
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        USB.lock().buses = core::mem::take(&mut self.0);
    }
}

pub(crate) struct Endpoints {
    boot: BootDevice,
    controller: PciAddress,
    #[cfg(feature = "desktop-usb-pair-port")]
    reads: port::Reads,
}

impl Endpoints {
    pub(crate) fn open(boot: BootDevice) -> Result<Self> {
        let controller = boot
            .controller(orbita_hw::read_config_u32)
            .ok_or("unverified USB PCI path")?;
        let mut pair = Self {
            boot, controller,
            #[cfg(feature = "desktop-usb-pair-port")]
            reads: port::Reads::default(),
        };
        pair.transfer(|device, host, interface| device.single_lun(host, interface))?;
        Ok(pair)
    }

    fn transfer<T>(
        &mut self,
        transfer: impl FnOnce(&mut Device, &mut Host, u8) -> Result<T>,
    ) -> Result<T> {
        self.selected(|device, host, interface| {
            if !device.attached(host) {
                return Err("USB storage changed before transfer");
            }
            let result = transfer(device, host, interface)?;
            if !device.attached(host) {
                return Err("USB storage changed during transfer");
            }
            Ok(result)
        })
    }

    // Authenticate the route anew for every stage under one exclusive
    // lease. Nothing can replace either the controller or the device.
    fn selected<T>(
        &mut self,
        run: impl FnOnce(&mut Device, &mut Host, u8) -> Result<T>,
    ) -> Result<T> {
        let mut lease = Lease::acquire()?;
        for bus in &mut lease.0 {
            let Some(device) = bus.devices.iter_mut().find(|d| d.disk == Some(0)) else {
                continue;
            };
            let host = &mut bus.host;
            let interface = device.storage_interface.ok_or("unverified BOT interface")?;
            if !device.route.direct()
                || device.hub.is_some()
                || !self
                    .boot
                    .matches_storage(self.controller, host.pci, device.port, interface)
            {
                return Err("USB boot path mismatch");
            }
            return run(device, host, interface);
        }
        Err("USB boot storage unavailable")
    }

    #[cfg(feature = "desktop-usb-pair-port")]
    fn read_stage(
        &mut self, stage: port::Stage<'_>, work: Option<&mut dyn FnMut()>,
    ) -> Result<usize> {
        let expected = match &stage {
            port::Stage::Command(data) => data.len(),
            port::Stage::Input(data) => data.len(),
        };
        // Each stage reacquires the lease and checks the complete route.
        let result = self.selected(|d, h, _| port::issue(d, h, stage, work));
        if result != Ok(expected) {
            self.reads = port::Reads::default();
        }
        result
    }
}

// Only the six commands produced by ReadOnlyDisk are permitted on OUT.
// Reject a raw data stage and every command addressing a second LUN.
fn read_command(cbw: &[u8]) -> bool {
    if cbw.len() != 31 || cbw[..4] != *b"USBC" || cbw[13] != 0 {
        return false;
    }
    match (cbw[12], cbw[14], cbw[15]) {
        (0, 6, 0) => cbw[8..12] == [0; 4], // TEST UNIT READY
        (128, 6, 0x03 | 0x12 | 0x1a) | (128, 10, 0x25 | 0x28) => true,
        _ => false,
    }
}

impl Bulk for Endpoints {
    fn send(&mut self, bytes: &[u8]) -> Result<usize> {
        if !read_command(bytes) {
            #[cfg(feature = "desktop-usb-pair-port")]
            {
                self.reads = port::Reads::default();
            }
            return Err("unverified USB command");
        }
        #[cfg(feature = "desktop-usb-pair-port")]
        if self.reads.command(bytes) {
            return self.read_stage(port::Stage::Command(bytes), None);
        }
        #[cfg(feature = "desktop-usb-port")]
        if port::ACTIVE_PATH {
            return self.selected(|d, h, _| port::issue(d, h, port::Stage::Command(bytes), None));
        }
        self.transfer(|device, host, _| device.bulk(host, Some(bytes), None, None))
    }

    fn recv(&mut self, bytes: &mut [u8]) -> Result<usize> {
        #[cfg(feature = "desktop-usb-pair-port")]
        if self.reads.input(bytes.len(), false) {
            return self.read_stage(port::Stage::Input(bytes), None);
        }
        #[cfg(feature = "desktop-usb-port")]
        if port::ACTIVE_PATH && (1..=65536).contains(&bytes.len()) {
            return self.selected(|d, h, _| port::issue(d, h, port::Stage::Input(bytes), None));
        }
        self.transfer(|device, host, _| device.bulk(host, None, Some(bytes), None))
    }

    fn recv_with_work(&mut self, bytes: &mut [u8], work: &mut dyn FnMut()) -> Result<usize> {
        // Only the READ(10) data phase carries a callback. Use the ordinary
        // device lease, route check, completion event and disconnect checks.
        #[cfg(feature = "desktop-usb-pair-port")]
        if self.reads.input(bytes.len(), true) {
            return self.read_stage(port::Stage::Input(bytes), Some(work));
        }
        #[cfg(feature = "desktop-usb-port")]
        if port::ACTIVE_PATH && (1..=65536).contains(&bytes.len()) {
            return self
                .selected(|d, h, _| port::issue(d, h, port::Stage::Input(bytes), Some(work)));
        }
        self.transfer(|device, host, _| device.bulk(host, None, Some(bytes), Some(work)))
    }

    fn start_out(&mut self, _: &[u8; 31], _: &[u8]) -> Result<()> {
        Err("protected USB source")
    }

    fn poll_status(&mut self, _: &mut [u8; 13]) -> Result<bool> {
        Err("protected USB source")
    }
}

#[cfg(any(feature = "desktop-usb-csw", feature = "desktop-csw-profile"))]
impl orbita_hw::usb_storage::StatusBulk for Endpoints {
    fn recv_staged(
        &mut self,
        dst: &mut [u8],
        work: Option<&mut dyn FnMut()>,
        accepted: &mut dyn FnMut(usize) -> Result<()>,
        csw: &mut [u8; 13],
    ) -> Result<usize> {
        let (boot, controller) = (self.boot, self.controller);
        self.transfer(|device, host, interface| {
            // Keep both buffers and both rings in the same exclusive
            // lease. Recheck the original route at the stage boundary.
            let checked = |n, device: &Device, host: &Host| {
                {
                    let inventory = USB.try_lock().ok_or("USB inventory busy")?;
                    if !ACTIVE.load(Ordering::Acquire) || inventory.disks != 1 || !inventory.buses.is_empty() {
                        return Err("lost USB lease");
                    }
                }
                if !device.route.direct()
                    || device.hub.is_some()
                    || device.disk != Some(0)
                    || device.storage_interface != Some(interface)
                    || !boot.matches_storage(controller, host.pci, device.port, interface)
                    || !device.attached(host)
                {
                    return Err("USB storage changed between stages");
                }
                accepted(n)
            };
            device.bulk_staged(host, dst, work, checked, csw)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::read_command;

    #[test]
    fn only_six_read_only_commands_and_lun_zero() {
        let mut frame = [0; 31];
        frame[..4].copy_from_slice(b"USBC");
        frame[14] = 6;
        assert!(read_command(&frame));
        frame[8] = 1;
        assert!(!read_command(&frame));
        frame[12] = 128;
        for length in [6, 10] {
            frame[14] = length;
            for op in 0..=255 {
                frame[15] = op;
                let admitted = matches!((length, op), (6, 3 | 0x12 | 0x1a) | (10, 0x25 | 0x28));
                assert_eq!(read_command(&frame), admitted);
            }
        }
        frame[15] = 0x28;
        assert!(read_command(&frame));
        frame[13] = 1;
        assert!(!read_command(&frame));
        frame[13] = 0;
        frame[12] = 0;
        assert!(!read_command(&frame));
        frame[12] = 128;
        frame[0] = 0;
        assert!(!read_command(&frame));
        assert!(!read_command(&frame[..30]));
    }
}
