//! Concrete kernel drivers bound through the `orbita-drivers` framework.
//!
//! Each driver here demonstrates one device class through the shared
//! probe → attach → start lifecycle:
//!
//! - `AhciStorageDriver` — PCI storage (standard build only)
//!   including the optional read-only FAT volume mounted at `/pkg`
//! - [`Ps2KeyboardDriver`] — legacy input device (i8042)
//! - [`AudioDriver`] — stereo audio for Intel 8086:2415
//! - [`EthernetDriver`] — Intel, virtio-net, Realtek and direct Orbita VM Ethernet
//!
//! Future drivers (virtio-gpu presentation, NVMe)
//! register the same way; see `docs/drivers.md`.

mod orbita_vm;

use orbita_std::Vec;
use orbita_drivers::{BindReport, DeviceClass, DeviceProbe, DriverManager};
use orbita_hw::PciBarKind;
use orbita_hw::network::{DMA32_BYTES, Model, NetworkDevice};
use orbita_platform as platform;

#[cfg(not(feature = "live-usb"))]
use crate::disk::SystemDisk;
#[cfg(not(feature = "live-usb"))]
use orbita_drivers::block::ahci_abar;
#[cfg(not(feature = "live-usb"))]
use orbita_hw::{AhciDisk, enable_bus_master};
#[cfg(not(feature = "live-usb"))]
use orbita_std::String;

// Only Output owns the AC97 DMA ring. Standalone programs enqueue bounded
// per-process chunks here and share its stereo render callback with the shell.
static PCM: spin::Mutex<Option<orbita_hw::ac97::Mixer>> = spin::Mutex::new(None);

pub(crate) fn pcm_enable(enabled: bool) {
    *PCM.lock() = enabled.then(orbita_hw::ac97::Mixer::default);
}

pub(crate) fn pcm_push(pid: u32, rate: u32, data: &[u8]) -> bool {
    PCM.lock().as_mut().is_some_and(|dev| dev.enqueue(pid, rate, data))
}

pub(crate) fn pcm_clear(pid: u32) {
    if let Some(dev) = PCM.lock().as_mut() { dev.clear(pid); }
}

pub(crate) fn pcm_pending(pid: u32) -> Option<usize> {
    PCM.lock().as_ref().map(|dev| dev.pending(pid))
}

pub(crate) fn pcm_clients(out: &mut [(u32, bool); orbita_hw::ac97::MAX_CLIENTS]) -> usize {
    let mut count = 0;
    if let Some(mixer) = PCM.lock().as_ref() {
        for (entry, client) in out.iter_mut().zip(mixer.clients()) {
            *entry = client;
            count += 1;
        }
    }
    count
}

pub(crate) fn pcm_mix(
    samples: &mut [i16], existing: bool, gain: impl FnMut(u32) -> u32,
    peaks: Option<&mut [(u32, u16); orbita_hw::ac97::MAX_CLIENTS]>,
) -> bool {
    use core::sync::atomic::{AtomicBool, Ordering};
    static REPORTED: AtomicBool = AtomicBool::new(false);
    let active = PCM.lock().as_mut().is_some_and(|m| m.mix_clients(samples, existing, gain, peaks));
    if active && !REPORTED.swap(true, Ordering::Relaxed) {
        platform::log_line("Orbita OS: ac97 PCM queued");
    }
    active
}

#[path = "drivers_audio.rs"]
mod audio;
#[path = "drivers_serial.rs"]
mod serial;
#[path = "drivers_usb.rs"]
mod usb;
pub(crate) use usb::UsbDriver;
pub(crate) use serial::SerialDriver;
pub(crate) use audio::AudioDriver;

/// Installed images bind the firmware boot controller and port. In
/// the development VM the dedicated controller carries the data disk
/// on port 0 and the read-only package image on port 1.
#[cfg(not(feature = "live-usb"))]
pub(crate) struct AhciStorageDriver {
    disk: Option<SystemDisk>,
    #[cfg(not(feature = "installed"))]
    esp_disk: Option<SystemDisk>,
    bound_at: Option<String>,
}

#[cfg(not(feature = "live-usb"))]
impl AhciStorageDriver {
    pub(crate) const fn new() -> Self {
        Self {
            disk: None,
            #[cfg(not(feature = "installed"))]
            esp_disk: None,
            bound_at: None,
        }
    }

    /// Take the bound OrbitaFS disk (used by the filesystem layer).
    pub(crate) fn take_disk(&mut self) -> Option<SystemDisk> {
        self.disk.take()
    }

    #[cfg(not(feature = "installed"))]
    /// Take the bound ESP FAT disk (mounted read-only as `/pkg`).
    pub(crate) fn take_esp_disk(&mut self) -> Option<SystemDisk> {
        self.esp_disk.take()
    }

    fn eligible(device: &DeviceProbe) -> bool {
        #[cfg(feature = "installed")]
        return crate::installed::origin().is_some_and(|source| {
            device.bus == 0 && device.device == source.sata.device
                && device.function == source.sata.function
        });
        // In development QEMU the builtin ICH9 belongs to firmware.
        #[cfg(not(feature = "installed"))]
        !(device.bus == 0 && device.device == 0x1F && device.function == 2)
    }
}

#[cfg(not(feature = "live-usb"))]
impl orbita_drivers::DriverTrait for AhciStorageDriver {
    fn name(&self) -> &'static str {
        "ahci-storage"
    }

    fn class(&self) -> DeviceClass {
        DeviceClass::Storage
    }

    fn probe(&self, device: &DeviceProbe) -> bool {
        Self::eligible(device) && ahci_abar(device).is_some()
    }

    fn attach(&mut self, device: &DeviceProbe) -> Result<(), &'static str> {
        if !Self::eligible(device) {
            return Err("ahci: firmware controller is reserved");
        }
        let abar = ahci_abar(device).ok_or("ahci: standard interface or BAR5 missing")?;
        platform::log_line_fmt(format_args!(
            "Orbita OS: ahci-storage found at {} abar=0x{:x}",
            device.location(),
            abar
        ));
        orbita_hw::set_debug_hook(|args| platform::log_line_fmt(args));

        enable_bus_master(orbita_hw::PciAddress {
            segment: 0,
            bus: device.bus,
            device: device.device,
            function: device.function,
        });

        #[cfg(feature = "installed")]
        {
            let origin = crate::installed::origin().ok_or("ahci: boot path missing")?;
            let disk = AhciDisk::probe(abar, origin.sata.port as usize)
                .map_err(|_| "ahci: system disk probe failed")?
                .ok_or("ahci: no disk on boot port")?;
            self.disk = Some(SystemDisk::installed(disk, origin.guid)?);
        }
        #[cfg(not(feature = "installed"))]
        {
            // Port 0: the persistent OrbitaFS disk (required).
            let disk = AhciDisk::probe(abar, 0)
                .map_err(|_| "ahci: port 0 probe failed")?
                .ok_or("ahci: port 0 has no disk")?;
            self.disk = Some(SystemDisk::Ahci(disk));

            // Port 1: the firmware ESP FAT drive (optional — the QEMU config
            // attaches it as bus 1 on the same controller).
            match AhciDisk::probe(abar, 1) {
                Ok(Some(esp)) => {
                    self.esp_disk = Some(SystemDisk::Ahci(esp));
                    platform::log_line("Orbita OS: ahci esp disk found on port 1");
                }
                _ => {
                    platform::log_line("Orbita OS: ahci esp disk not present (port 1)");
                }
            }
        }

        self.bound_at = Some(device.location());
        Ok(())
    }

    fn start(&mut self) -> Result<(), &'static str> {
        if self.disk.is_none() {
            return Err("ahci: start before attach");
        }
        Ok(())
    }

    fn as_any(&mut self) -> &mut dyn core::any::Any {
        self
    }
}

/// A high heap cannot back the legacy RTL8139's 32-bit DMA engine. Reserve
/// ten loader-data pages before ExitBootServices in that case only.
pub(crate) fn reserve_network_dma32(heap_end: usize) -> Option<&'static mut [u8]> {
    use uefi::boot::{AllocateType, MemoryType, allocate_pages};
    if heap_end <= 1usize << 32 {
        return None;
    }
    let pages = DMA32_BYTES.div_ceil(orbita_mm::PAGE_SIZE);
    let block = allocate_pages(AllocateType::MaxAddress(u32::MAX as u64), MemoryType::LOADER_DATA, pages).ok()?;
    // SAFETY: LOADER_DATA stays reserved after ExitBootServices. This
    // allocation is exclusively transferred to at most one legacy NIC.
    unsafe {
        core::ptr::write_bytes(block.as_ptr(), 0, DMA32_BYTES);
        Some(core::slice::from_raw_parts_mut(block.as_ptr(), DMA32_BYTES))
    }
}

/// Keep the first working link or the first disconnected NIC if all are down.
pub(crate) struct EthernetDriver {
    nic: Option<NetworkDevice>,
    dma32: Option<&'static mut [u8]>,
}

impl EthernetDriver {

    /// Take the bound NIC (the kernel polls it from its main loop).
    pub(crate) fn take_nic(&mut self) -> Option<NetworkDevice> {
        self.nic.take()
    }
}

/// One cold-path snapshot for the serial log and the engineering image.
/// Do not read any registers or probe an adapter while formatting this list.
pub(crate) fn ethernet_inventory(
    pci: &orbita_hw::PciInventory,
    report: &BindReport,
    selected: Option<&NetworkDevice>,
    mut emit: impl FnMut(&str, &str),
) {
    use orbita_drivers::BindStatus;

    for card in pci.devices() {
        if (card.class_code.class, card.class_code.subclass) != (2, 0) {
            continue;
        }
        let (vendor, device) = card.vendor_device_id();
        let addr = card.address;
        let bdf = alloc::format!("{:02x}:{:02x}.{}", addr.bus, addr.device, addr.function);
        let direct = NetworkDevice::matches_orbita_vm(crate::vm::active(), addr, (vendor, device));
        let name = if direct {
            "Orbita VM Ethernet"
        } else {
            orbita_hw::network::pci_name(vendor, device).unwrap_or("Unknown controller")
        };
        let record = report.records.iter().find(|r| r.driver == "ethernet" && r.device == bdf);
        let state = if selected.is_some_and(|nic| nic.address() == addr && nic.pci_id() == (vendor, device)) {
            "active"
        } else if let Some(record) = record {
            match &record.status {
                BindStatus::Bound => "inactive",
                BindStatus::AttachFailed(_) => "unbound · attach failed",
                BindStatus::StartFailed(_) => "unbound · start failed",
            }
        } else if !direct && Model::from_pci(vendor, device).is_none() {
            "unbound · no matching driver"
        } else {
            "unbound · not selected"
        };
        let detail = alloc::format!("{vendor:04x}:{device:04x} rev {:02x} · {bdf} · {state}", card.revision);
        emit(name, &detail);
    }
}

impl orbita_drivers::DriverTrait for EthernetDriver {
    fn name(&self) -> &'static str {
        "ethernet"
    }

    fn class(&self) -> DeviceClass {
        DeviceClass::Net
    }

    fn probe(&self, device: &DeviceProbe) -> bool {
        if !device.is_pci_class(2, 0) || self.nic.as_ref().is_some_and(NetworkDevice::link_up) {
            return false;
        }
        if crate::vm::active() {
            orbita_vm::matches(device)
        } else {
            Model::from_pci(device.vendor_id, device.device_id).is_some()
        }
    }

    fn attach(&mut self, device: &DeviceProbe) -> Result<(), &'static str> {
        let nic = if crate::vm::active() {
            // SAFETY: only the direct-boot BSP binds this device.
            unsafe { orbita_vm::attach(device)? }
        } else {
            let address = orbita_hw::PciAddress {
                segment: 0,
                bus: device.bus,
                device: device.device,
                function: device.function,
            };
            let id = (device.vendor_id, device.device_id);
            let dma32 = if Model::from_pci(id.0, id.1) == Some(Model::Rtl8139) {
                self.dma32.take()
            } else {
                None
            };
            // SAFETY: the BSP owns PCI configuration access and this function.
            // Boot mappings and the DMA heap are identity-mapped.
            unsafe { NetworkDevice::probe(address, id, dma32)? }
        };
        platform::log_line_fmt(format_args!(
            "Orbita OS: {} up at {} mac={:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x} link={}",
            nic.label(), device.location(),
            nic.mac()[0],
            nic.mac()[1],
            nic.mac()[2],
            nic.mac()[3],
            nic.mac()[4],
            nic.mac()[5],
            nic.link_up()
        ));
        if self.nic.is_none() || nic.link_up() {
            self.nic = Some(nic);
        }
        Ok(())
    }

    fn start(&mut self) -> Result<(), &'static str> {
        if self.nic.is_none() {
            return Err("ethernet: start before attach");
        }
        Ok(())
    }

    fn as_any(&mut self) -> &mut dyn core::any::Any {
        self
    }
}

/// Legacy PS/2 keyboard input driver (i8042 controller).
pub(crate) struct Ps2KeyboardDriver {
    present: bool,
}

impl Ps2KeyboardDriver {
    pub(crate) const fn new() -> Self {
        Self { present: false }
    }
}

impl orbita_drivers::DriverTrait for Ps2KeyboardDriver {
    fn name(&self) -> &'static str {
        "ps2-keyboard"
    }

    fn class(&self) -> DeviceClass {
        DeviceClass::Input
    }

    fn probe(&self, device: &DeviceProbe) -> bool {
        device.legacy_id == "ps2-keyboard"
    }

    fn attach(&mut self, _device: &DeviceProbe) -> Result<(), &'static str> {
        match orbita_hw::probe_ps2_controller() {
            orbita_hw::Ps2Status::Present { config_byte } => {
                platform::log_line_fmt(format_args!(
                    "Orbita OS: ps2 controller present config=0x{:02x}",
                    config_byte
                ));
                self.present = true;
                Ok(())
            }
            orbita_hw::Ps2Status::NotResponding => Err("ps2: controller not responding"),
        }
    }

    fn start(&mut self) -> Result<(), &'static str> {
        if !self.present {
            return Err("ps2: start before attach");
        }
        if orbita_hw::initialize_keyboard() {
            platform::log_line("Orbita OS: ps2 keyboard initialized for polling input");
            Ok(())
        } else {
            Err("ps2: keyboard initialization failed")
        }
    }

    fn as_any(&mut self) -> &mut dyn core::any::Any {
        self
    }
}

/// Build [`DeviceProbe`] observations for every discovered PCI device.
pub(crate) fn pci_probes(inventory: &orbita_hw::PciInventory) -> Vec<DeviceProbe> {
    inventory
        .devices()
        .iter()
        .map(|device| {
            let mut bars = [None; 6];
            for (index, slot) in device.bars.iter().enumerate() {
                if let Some(bar) = slot {
                    if matches!(bar.kind, PciBarKind::Mmio32 | PciBarKind::Mmio64) {
                        bars[index] = Some(bar.base);
                    }
                }
            }
            DeviceProbe::pci(
                device.address.bus,
                device.address.device,
                device.address.function,
                device.vendor_id.0,
                device.device_id.0,
                device.class_code.class,
                device.class_code.subclass,
                device.class_code.programming_interface,
                bars,
            )
        })
        .collect()
}

/// Register the built-in kernel drivers and run the bind pipeline over
/// `probes`. Returns the manager for later service access.
pub(crate) fn bind_builtin_drivers(probes: &[DeviceProbe], allow_storage: bool, inventory: &orbita_hw::PciInventory,
    diagnostic: Option<orbita_hw::xhci_observation::Observation>,
    dma32: Option<&'static mut [u8]>) -> (DriverManager, BindReport) {
    let mut manager = DriverManager::new();
    // A Live build has no AHCI driver type or registration, including
    // when the boot USB is absent or the profile cannot be opened.
    #[cfg(not(feature = "live-usb"))]
    if allow_storage {
        manager.register(orbita_std::Box::new(AhciStorageDriver::new()));
    }
    #[cfg(feature = "live-usb")]
    let _ = allow_storage;
    manager.register(orbita_std::Box::new(Ps2KeyboardDriver::new()));
    #[cfg(all(feature = "installed", not(feature = "live-usb")))]
    let ethernet = crate::installed::ethernet();
    #[cfg(any(not(feature = "installed"), feature = "live-usb"))]
    let ethernet = true;
    if ethernet {
        manager.register(orbita_std::Box::new(EthernetDriver { nic: None, dma32 }));
    }
    if probes.iter().any(AudioDriver::matches) {
        manager.register(orbita_std::Box::new(AudioDriver::default()));
    }
    if let Some(serial) = SerialDriver::detect(inventory) {
        manager.register(orbita_std::Box::new(serial));
    }
    if let Some(usb) = diagnostic.and_then(|obs| UsbDriver::detect(inventory,obs)) {
        manager.register(orbita_std::Box::new(usb));
    }
    let report = manager.bind_all(probes);
    (manager, report)
}

/// Print a compact bind summary to the boot console.
pub(crate) fn log_bind_report(report: &BindReport) {
    for record in &report.records {
        match &record.status {
            orbita_drivers::BindStatus::Bound => platform::log_line_fmt(format_args!(
                "Orbita OS: driver {} bound to {}",
                record.driver, record.device
            )),
            orbita_drivers::BindStatus::AttachFailed(reason) => platform::log_line_fmt(
                format_args!(
                    "Orbita OS: driver {} attach failed at {}: {}",
                    record.driver, record.device, reason
                ),
            ),
            orbita_drivers::BindStatus::StartFailed(reason) => platform::log_line_fmt(
                format_args!(
                    "Orbita OS: driver {} start failed at {}: {}",
                    record.driver, record.device, reason
                ),
            ),
        }
    }
}
