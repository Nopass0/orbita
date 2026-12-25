//! Bind only the optional Ethernet function on the direct-boot guest.
//! Matching the synthetic vendor/device on a firmware boot is insufficient.
use crate::vm;
use orbita_drivers::DeviceProbe;
use orbita_hw::{
    PciAddress,
    network::{NetworkDevice, VmNetworkIo},
    read_config_u32,
};
use orbita_proto::vm::{NET_MAC, NET_RX, NET_RX_BUFFER, NET_STATUS, NET_TX, NET_TX_BUFFER};

fn address(device: &DeviceProbe) -> PciAddress {
    PciAddress {
        segment: 0,
        bus: device.bus,
        device: device.device,
        function: device.function,
    }
}

pub(super) fn matches(device: &DeviceProbe) -> bool {
    device.is_pci_class(2, 0)
        && NetworkDevice::matches_orbita_vm(
            vm::active(),
            address(device),
            (device.vendor_id, device.device_id),
        )
}

/// # Safety
/// The direct-boot BSP must exclusively own PCI configuration and bind
/// at most one adapter to the two reserved low-memory pages.
pub(super) unsafe fn attach(device: &DeviceProbe) -> Result<NetworkDevice, &'static str> {
    if !matches(device) {
        return Err("orbita-vm: direct-boot Ethernet unavailable");
    }
    let address = address(device);
    let id = (device.vendor_id, device.device_id);
    if read_config_u32(address, 0) != (u32::from(id.1) << 16 | u32::from(id.0))
        || read_config_u32(address, 8) >> 16 != 0x0200
    {
        return Err("orbita-vm: Ethernet PCI function changed");
    }
    let io = VmNetworkIo {
        mac: NET_MAC,
        status: NET_STATUS,
        tx: NET_TX,
        rx: NET_RX,
        tx_buffer: NET_TX_BUFFER,
        rx_buffer: NET_RX_BUFFER,
        input: vm::input,
        output: vm::output,
    };
    // SAFETY: vm::active is set only by the validated direct entry.
    // Both pages lie in its reserved identity-mapped area. No IRQ or
    // other CPU can use this mailbox during the synchronous transaction.
    unsafe { NetworkDevice::orbita_vm(vm::active(), address, id, io) }
}
