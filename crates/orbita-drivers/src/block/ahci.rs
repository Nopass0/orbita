//! PCI resource selection for standard AHCI SATA controllers.

use crate::DeviceProbe;

/// Returns the nonzero BAR5 MMIO base for a standard PCI AHCI controller.
///
/// `device` is a decoded PCI observation. This function requires PCI class
/// 01:06:01 (mass storage, Serial ATA, AHCI) and never substitutes another
/// BAR for ABAR. A return value of `None` means the required interface or
/// resource was not advertised. The caller must still verify platform
/// ownership before accessing registers or enabling DMA.
///
/// # Examples
///
/// ```
/// use orbita_drivers::{DeviceProbe, block::ahci_abar};
/// let mut bars = [None; 6];
/// bars[5] = Some(0xfebf_0000);
/// let dev = DeviceProbe::pci(0, 4, 0, 0x8086, 0x2922, 1, 6, 1, bars);
/// assert_eq!(ahci_abar(&dev), Some(0xfebf_0000));
/// ```
pub fn ahci_abar(device: &DeviceProbe) -> Option<u64> {
    if !device.is_pci_class(0x01, 0x06) || device.programming_interface != 0x01 {
        return None;
    }
    device.pci_mmio_bar(5).filter(|&base| base != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pci(class: u8, subclass: u8, interface: u8, abar: Option<u64>) -> DeviceProbe {
        let mut bars = [None; 6];
        bars[0] = Some(0x1000);
        bars[5] = abar;
        DeviceProbe::pci(0, 4, 0, 0x8086, 0x2922, class, subclass, interface, bars)
    }

    #[test]
    fn uses_bar5_even_if_bar0_exists() {
        assert_eq!(ahci_abar(&pci(1, 6, 1, Some(0x2000))), Some(0x2000));
    }

    #[test]
    fn rejects_absent_or_zero_bar5_without_falling_back() {
        assert_eq!(ahci_abar(&pci(1, 6, 1, None)), None);
        assert_eq!(ahci_abar(&pci(1, 6, 1, Some(0))), None);
    }

    #[test]
    fn rejects_other_sata_interfaces_raid_and_legacy() {
        for probe in [
            pci(1, 6, 0, Some(0x2000)),
            pci(1, 4, 1, Some(0x2000)),
            pci(2, 6, 1, Some(0x2000)),
            DeviceProbe::legacy("test"),
        ] {
            assert_eq!(ahci_abar(&probe), None);
        }
    }
}
