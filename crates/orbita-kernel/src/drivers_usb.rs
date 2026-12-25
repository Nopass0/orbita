//! Bind a dedicated, firmware-identified QEMU USB controller. Merely
//! installing the driver cannot start enumeration or emit diagnostics.
use orbita_drivers::{DeviceClass, DeviceProbe, DriverTrait};
use orbita_hw::{PciDevice, PciInventory, xhci_debug::SerialPort, xhci_observation::Observation};

pub(crate) struct UsbDriver {
    device: PciDevice,
    observation: Observation,
    port: Option<SerialPort>,
}

impl UsbDriver {
    pub(super) fn detect(inventory: &PciInventory, observation: Observation) -> Option<Self> {
        if observation.layout().ports != 1 {
            return None;
        }
        let device = inventory
            .devices()
            .iter()
            .find(|dev| observation.matches_inventory(dev))?
            .clone();
        Some(Self {
            device,
            observation,
            port: None,
        })
    }
    pub(crate) fn take(&mut self) -> Option<SerialPort> {
        self.port.take()
    }
}

impl DriverTrait for UsbDriver {
    fn name(&self) -> &'static str {
        "xhci-debug"
    }
    fn class(&self) -> DeviceClass {
        DeviceClass::Bus
    }
    fn probe(&self, probe: &DeviceProbe) -> bool {
        let a = self.observation.address();
        probe.is_pci_id(0x1b36, 0x000d)
            && (a.bus, a.device, a.function) == (probe.bus, probe.device, probe.function)
    }
    fn attach(&mut self, probe: &DeviceProbe) -> Result<(), &'static str> {
        if !self.probe(probe) || self.port.is_some() {
            return Err("xHCI controller already taken");
        }
        // SAFETY: the firmware relinquished this single-port PCI function on
        // ExitBootServices. BAR and coherent heap retain their physical mappings.
        self.port = Some(unsafe { SerialPort::bind(&self.device, &self.observation) }?);
        Ok(())
    }
    fn start(&mut self) -> Result<(), &'static str> {
        self.port.as_ref().map(|_| ()).ok_or("xHCI not attached")
    }
    fn as_any(&mut self) -> &mut dyn core::any::Any {
        self
    }
}
