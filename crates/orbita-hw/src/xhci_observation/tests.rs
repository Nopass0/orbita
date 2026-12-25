use super::*;
use crate::{PciBar, PciBarKind, PciClassCode, PciDeviceId, PciVendorId};

const ADDRESS: PciAddress = PciAddress { segment: 0, bus: 0, device: 7, function: 0 };
const PREFIX: [u8; 28] = [
    0x40, 0, 0, 1, 64, 64, 0, 8, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0x30, 0, 0, 0, 0x10, 0, 0,
];

fn endpoint() -> PciDevice {
    PciDevice {
        address: ADDRESS,
        vendor_id: PciVendorId(0x1b36),
        device_id: PciDeviceId(0x000d),
        class_code: PciClassCode { class: 0x0c, subclass: 3, programming_interface: 0x30 },
        revision: 1, header_type: 0, bars: [Some(PciBar {
            kind: PciBarKind::Mmio64, base: 0x12_0020_4000, size: 0,
        }), None, None, None, None, None],
        capabilities: [None; 8], capability_count: 0,
        msi_capable: false, msix_capable: false,
        virtio_transport: None, virtio_device_type: None,
    }
}

fn observation() -> Observation {
    Observation::new(ADDRESS, 0x0020_4004, 0x12, 0x4000, &PREFIX).unwrap()
}

#[test]
fn accepts_same_inventory_and_known_consistent_size() {
    let seen = observation();
    let mut device = endpoint();
    assert!(seen.matches_inventory(&device));
    device.bars[0].as_mut().unwrap().size = 0x4000;
    assert!(seen.matches_inventory(&device));
    assert_eq!(seen.layout().version, 0x0100);
}

#[test]
fn refuses_altered_location_identity_class_and_bar_information() {
    let seen = observation();
    let mut device = endpoint();
    device.address.device = 9;
    assert!(!seen.matches_inventory(&device));
    device = endpoint();
    device.device_id = PciDeviceId(0x0194);
    assert!(!seen.matches_inventory(&device));
    device = endpoint();
    device.class_code.programming_interface = 0x20;
    assert!(!seen.matches_inventory(&device));
    device = endpoint();
    device.bars[0].as_mut().unwrap().base += 1 << 32;
    assert!(!seen.matches_inventory(&device));
    device = endpoint();
    device.bars[0].as_mut().unwrap().size = 0x8000;
    assert!(!seen.matches_inventory(&device));
    device.bars[0] = None;
    assert!(!seen.matches_inventory(&device));
}

#[test]
fn refuses_unassigned_nonmemory_misaligned_and_overflowing_ranges() {
    for (addr, low, high, length) in [
        (ADDRESS, 4, 0, 0x4000),
        (ADDRESS, 0x0020_4001, 0x12, 0x4000),
        (ADDRESS, 0x0020_5004, 0x12, 0x4000),
        (ADDRESS, 0x0020_4004, 0x12, 0x4010),
        (ADDRESS, 0xffff_c004, u32::MAX, 0x4000),
        (PciAddress { segment: 1, ..ADDRESS }, 0x0020_4004, 0x12, 0x4000),
    ] {
        assert!(Observation::new(addr, low, high, length, &PREFIX).is_none());
    }
    assert!(Observation::new(ADDRESS, 0x0020_4004, 0x12, 0x4000, &[0; 28]).is_none());
}
