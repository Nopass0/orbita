//! Optional virtio-console controller for named, explicitly attached services.
use orbita_drivers::{DeviceClass, DeviceProbe, DriverTrait};
use orbita_hw::{PciDevice, PciInventory, VirtioDeviceType, virtio_serial::Serial};

pub(crate) struct SerialDriver {
    device: PciDevice,
    serial: Option<Serial>,
}

impl SerialDriver {
    pub(super) fn detect(inventory: &PciInventory) -> Option<Self> {
        let device = inventory
            .devices()
            .iter()
            .find(|dev| dev.virtio_device_type == Some(VirtioDeviceType::Console))?;
        Some(Self {
            device: device.clone(),
            serial: None,
        })
    }

    pub(crate) fn take(&mut self) -> Option<Serial> {
        self.serial.take()
    }
}

impl DriverTrait for SerialDriver {
    fn name(&self) -> &'static str {
        "virtio-serial"
    }
    fn class(&self) -> DeviceClass {
        DeviceClass::Bus
    }
    fn probe(&self, probe: &DeviceProbe) -> bool {
        let pci = self.device.address;
        probe.is_pci_id(0x1af4, self.device.device_id.0)
            && (pci.bus, pci.device, pci.function) == (probe.bus, probe.device, probe.function)
    }
    fn attach(&mut self, probe: &DeviceProbe) -> Result<(), &'static str> {
        if !self.probe(probe) || self.serial.is_some() {
            return Err("virtio-serial: wrong controller");
        }
        // SAFETY: exclusive binding before the first GUI iteration. All queue
        // allocations use the contiguous, identity-mapped kernel heap.
        self.serial =
            Some(unsafe { Serial::init(&self.device) }.map_err(|_| "virtio-serial: MULTIPORT unavailable")?);
        Ok(())
    }
    fn start(&mut self) -> Result<(), &'static str> {
        self.serial
            .as_ref()
            .map(|_| ())
            .ok_or("virtio-serial: attach required")
    }
    fn as_any(&mut self) -> &mut dyn core::any::Any {
        self
    }
}
