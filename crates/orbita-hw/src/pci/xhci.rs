//! Read-only classification of xHCI from an already captured PCI header.

use super::{PciBar, PciBarKind, PciClassCode, PciDevice};

/// Validation result for a discovered PCI xHCI function.
///
/// A candidate is not a bound or started device. PCI inventory does not
/// measure BAR size or map the controller's register space.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum XhciPciProbe {
    /// The function does not advertise the xHCI class triplet.
    NotXhci,
    /// The class matches, but its header is not a Type 0 endpoint.
    WrongHeader,
    /// BAR0 is absent, unassigned, or not a 64-bit memory BAR.
    MissingMmio64Bar0,
    /// Assigned BAR0 from PCI configuration; its length is still unknown.
    Candidate(PciBar),
}

/// Classifies an already read PCI device, regardless of vendor.
///
/// Takes a borrowed device snapshot and returns its classification without
/// reading MMIO, writing configuration, enabling DMA or reserving IRQs.
pub fn probe_xhci_pci(device: &PciDevice) -> XhciPciProbe {
    if !is_xhci_class(device.class_code) {
        return XhciPciProbe::NotXhci;
    }
    if device.normalized_header_type() != 0 {
        return XhciPciProbe::WrongHeader;
    }
    match device.bars[0] {
        Some(bar) if bar.kind == PciBarKind::Mmio64 && bar.base != 0 => XhciPciProbe::Candidate(bar),
        _ => XhciPciProbe::MissingMmio64Bar0,
    }
}

/// Takes a PCI class triplet and returns true only for xHCI (0c/03/30).
///
/// ```
/// use orbita_hw::{is_xhci_class, PciClassCode};
/// assert!(is_xhci_class(PciClassCode {
///     class: 0x0c, subclass: 0x03, programming_interface: 0x30,
/// }));
/// ```
pub const fn is_xhci_class(code: PciClassCode) -> bool {
    matches!((code.class, code.subclass, code.programming_interface), (0x0c, 0x03, 0x30))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PciAddress, PciVendorId, PciDeviceId};

    fn device() -> PciDevice {
        PciDevice {
            address: PciAddress { segment: 0, bus: 5, device: 2, function: 2 },
            vendor_id: PciVendorId(0x1b36), device_id: PciDeviceId(0x000d),
            class_code: PciClassCode { class: 0x0c, subclass: 0x03, programming_interface: 0x30 },
            revision: 1, header_type: 0, bars: [None; 6],
            capabilities: [None; 8], capability_count: 0,
            msi_capable: false, msix_capable: true,
            virtio_transport: None, virtio_device_type: None,
        }
    }

    #[test]
    fn accepts_exact_class_and_full_64_bit_base_on_multifunction_endpoint() {
        let mut dev = device();
        dev.header_type = 0x80;
        let bar = PciBar { kind: PciBarKind::Mmio64, base: 0xc0_0000_4000, size: 0 };
        dev.bars[0] = Some(bar);
        assert_eq!(probe_xhci_pci(&dev), XhciPciProbe::Candidate(bar));
        dev.vendor_id = PciVendorId(0x8086);
        assert_eq!(probe_xhci_pci(&dev), XhciPciProbe::Candidate(bar));
    }

    #[test]
    fn excludes_ehci_and_other_pci_classes_without_using_vendor_id() {
        let mut dev = device();
        for pi in [0x00, 0x10, 0x20, 0x31, 0x80, 0xfe] {
            dev.class_code.programming_interface = pi;
            assert_eq!(probe_xhci_pci(&dev), XhciPciProbe::NotXhci);
        }
        dev.class_code.programming_interface = 0x30;
        dev.class_code.subclass = 0x02;
        assert_eq!(probe_xhci_pci(&dev), XhciPciProbe::NotXhci);
    }

    #[test]
    fn does_not_promote_other_slots_or_unassigned_resources() {
        let mut dev = device();
        let bar = PciBar { kind: PciBarKind::Mmio64, base: 0x4000, size: 0 };
        dev.bars[2] = Some(bar);
        assert_eq!(probe_xhci_pci(&dev), XhciPciProbe::MissingMmio64Bar0);
        for unsuitable in [
            PciBar { base: 0, ..bar }, PciBar { kind: PciBarKind::IoPort, ..bar },
            PciBar { kind: PciBarKind::Mmio32, ..bar },
        ] {
            dev.bars[0] = Some(unsuitable);
            assert_eq!(probe_xhci_pci(&dev), XhciPciProbe::MissingMmio64Bar0);
        }
        dev.header_type = 1;
        dev.bars[0] = Some(bar);
        assert_eq!(probe_xhci_pci(&dev), XhciPciProbe::WrongHeader);
    }
}
