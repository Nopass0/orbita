//! Register only if an Intel 82801AA is present. The ordinary PIT-only
//! configuration keeps its original set of bound devices.
use orbita_drivers::{DeviceClass, DeviceProbe, DriverTrait};
use orbita_hw::{PciAddress, audio::ac97::Ac97};

#[derive(Default)]
pub(crate) struct AudioDriver(Option<Ac97>);

impl AudioDriver {
    pub(super) fn matches(probe: &DeviceProbe) -> bool {
        probe.is_pci_id(0x8086, 0x2415) && probe.is_pci_class(4, 1)
    }

    pub(crate) fn take(&mut self) -> Option<Ac97> {
        self.0.take()
    }
}

impl DriverTrait for AudioDriver {
    fn name(&self) -> &'static str {
        "ac97"
    }
    fn class(&self) -> DeviceClass {
        DeviceClass::Sound
    }
    fn probe(&self, probe: &DeviceProbe) -> bool {
        Self::matches(probe)
    }
    fn attach(&mut self, probe: &DeviceProbe) -> Result<(), &'static str> {
        let address = PciAddress {
            segment: 0,
            bus: probe.bus,
            device: probe.device,
            function: probe.function,
        };
        // SAFETY: exclusive device binding at boot. The contiguous kernel
        // heap is identity-mapped, and probe bounds DMA addresses to 32 bits.
        self.0 = Some(unsafe { Ac97::probe(address)? });
        Ok(())
    }
    fn start(&mut self) -> Result<(), &'static str> {
        self.0.as_ref().map(|_| ()).ok_or("AC97: attach required")
    }
    fn as_any(&mut self) -> &mut dyn core::any::Any {
        self
    }
}
