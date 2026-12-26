#![no_std]

//! Hardware primitives shared by Orbita kernel and driver layers.
//!
//! This crate stays intentionally low-level: MMIO ranges, IRQ lines, APIC
//! identities, PCI addresses, and timer metadata live here so the rest of the
//! workspace can talk about hardware without binding to one backend.

extern crate alloc;

mod ahci;
pub mod ac97;
mod apic;
mod e1000;
pub mod network;
mod irq;
mod pci;
pub use pci::bar_resource;
mod ps2;
pub mod smbios;
mod smp;
mod timer;
mod transport;
pub mod audio;
pub mod bluetooth;
pub mod usb_config;
pub mod usb_control;
pub mod usb_hid;
pub mod usb_storage;
pub mod virtio;
pub mod virtio_gpu;
pub mod virtio_input;
pub mod virtio_rng;
pub mod virtio_serial;
pub mod xhci_layout;
pub mod xhci_debug;
pub mod xhci;
pub mod xhci_observation;

pub use ahci::{AhciDisk, AhciError, StorageKind, set_debug_hook};
pub use e1000::{E1000, E1000Error, E1000Stats, RX_IRQ};
pub use apic::{
    ApicId, ApicKind, CpuLocalId, InterruptBootstrap, InterruptController,
    InterruptDeliveryMode, IoApicInfo, IoApicRoute, LocalApicInfo, bootstrap_interrupts,
    probe_io_apic, probe_local_apic, route_net_irq,
};
pub use irq::{
    IRQ_BASE_VECTOR, IdtInstallReport, InterruptLine, IrqEdge, IrqPolarity, KEYBOARD_VECTOR,
    SPURIOUS_VECTOR, TIMER_VECTOR, dispatch, install_bootstrap_idt, register_handler,
};
pub use pci::{enable_bus_master, read_config_u8, read_config_u32, write_config_u32, VirtioDeviceType,
    PciAddress, PciBar, PciBarKind, PciClassCode, PciDevice, PciDeviceId, PciInventory,
    PciVendorId, XhciPciProbe, is_xhci_class, probe_xhci_pci,
};
pub use ps2::{
    Ps2Status, initialize_keyboard, poll_data as poll_ps2_data, probe_controller as probe_ps2_controller,
};
pub use smp::{SmpInfo, probe as probe_smp};
pub use timer::{
    ClockSource, LapicTimerState, TimerPlan, TimerTick, TimerTopology, bootstrap_plan,
    prepare_lapic_timer,
};
pub use transport::{MmioRegion, PortIoRange, SharedMemoryWindow};
