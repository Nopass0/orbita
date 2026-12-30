#![no_main]
#![no_std]
#![feature(alloc_error_handler)]

extern crate alloc;

#[cfg(target_os = "uefi")]
mod entropy;

use alloc::vec::Vec;
use alloc::vec;
use alloc::format;
use core::alloc::Layout;
use core::fmt::Write;
use core::sync::atomic::{AtomicPtr, AtomicU64, Ordering};
use orbita_desktop::{DesktopRenderer, RedrawScope};
use orbita_core::{
    AppLaunchState, BootSummary, DesktopChromeState, DesktopPointerState, DesktopWorkspaceState, RuntimeEventBuffer,
};
use orbita_drivers::{DeviceManager, DriverRegistry, PciObservation, SystemDeviceKind};
use orbita_fs::{
    BlockAddress, BlockDeviceInfo, BlockSize, FilesystemRuntime, FsCapabilities, FsFeature,
    FsLayout, FsMountDescriptor, FsPartition, MemoryVolume, SpaceReservation, VolumeId,
    VolumeSpaceStats,
};
use orbita_fs::diskfs::OrbitaDiskFs;
use orbita_hw::{
    KEYBOARD_VECTOR, PciInventory, TIMER_VECTOR, bootstrap_interrupts, bootstrap_plan, dispatch,
    install_bootstrap_idt, poll_ps2_data, prepare_lapic_timer, probe_local_apic, probe_smp,
    register_handler,
};
use orbita_mm::{BootstrapFrameAllocator, KernelAllocator, PAGE_SIZE, try_desktop_boot_heap};
use orbita_net::{Ipv4Address, NetworkInterface, NetworkStack, NicDriverKind};
use orbita_process::{OrbExecBuilder, ProcessEngine};
use orbita_platform as platform;
use orbita_proto::{BootInfo, PlatformKind};
use orbita_runtime::{LocalExecutor, TaskSpec};
use orbita_shell::{ShellEnvironment, ShellOutput, ShellRuntime, ShellSystemInfo};
use orbita_std::{BTreeMap, String, VecDeque, diagnostics, memory, println};
use orbita_video::{FrameCompositor, Framebuffer};
use uefi::boot::{self as uefi_boot, AllocateType, MemoryType};
use uefi::mem::memory_map::{MemoryMap, MemoryType as UefiMemoryType};
use uefi::prelude::*;

mod abi;
mod scheduler;
mod net_irq;
mod server;
mod appearance;
mod boot;
mod vm;
mod console;
mod config;
#[cfg(all(feature = "keyboard-candidate-probe", not(feature = "live-usb"), not(feature = "keyboard-installed-persist")))]
mod keyboard_candidate;
#[cfg(all(feature = "keyboard-installed-probe", not(feature = "live-usb")))]
mod keyboard_installed;
mod disk;
#[cfg(feature = "desktop-source-window")]
mod source_system;
mod drivers;
mod seed;
#[cfg(feature = "test-kit")]
mod test_kit;
mod ui;
mod input;
mod paging_setup;
mod hosts;
mod gui;
mod xhci_firmware;
#[cfg(any(feature = "live-usb", feature = "installed"))]
mod live;
#[cfg(all(feature = "installed", not(feature = "live-usb")))]
mod installed;
mod usb;

const LIVE_USB: bool = cfg!(feature = "live-usb");
// The diagnostic and USB-debug builds reserve their controller for the
// firmware observer or serial port. Never bind a second driver to it.
const USB_INPUT: bool = LIVE_USB || !cfg!(any(feature = "xhci-firmware-probe", feature = "server"));

use boot::*;
use console::*;
use config::*;
use disk::*;
use seed::*;
use ui::*;
use input::*;

pub(crate) const NEBULAFS_FEATURES: &[FsFeature] = &[
    FsFeature::Journaling,
    FsFeature::CopyOnWrite,
    FsFeature::Extents,
    FsFeature::Compression,
    FsFeature::Checksums,
];

pub(crate) static TIMER_IRQ_COUNT: AtomicU64 = AtomicU64::new(0);

pub(crate) static KEYBOARD_IRQ_COUNT: AtomicU64 = AtomicU64::new(0);

#[global_allocator]
static ALLOCATOR: KernelAllocator = KernelAllocator::new();

#[entry]
fn main() -> Status {
    uefi::helpers::init().unwrap();
    platform::init_early_console();
    platform::log_line("Orbita OS: UEFI entry reached");

    // Do not reserve memory, start a controller or fall back to another
    // volume if the firmware did not boot the expected system partition.
    #[cfg(all(feature = "installed", not(feature = "live-usb")))]
    if let Err(error) = installed::identify() {
        platform::log_line_fmt(format_args!("Orbita OS: installed boot refused ({error})"));
        return Status::UNSUPPORTED;
    }

    let mut gop = if server::requested() {
        platform::log_line("Orbita OS: server profile (GOP skipped)");
        None
    } else {
        Some(open_graphics_output().unwrap_or_else(|status| {
            platform::log_line("Orbita OS: GOP unavailable");
            halt_with_status(status)
        }))
    };

    // Reserve the native-application load region (matches the orbita-build
    // linker base) BEFORE the heap allocation, so UEFI never hands these
    // pages to the kernel heap or anything else.
    let app_region = uefi_boot::allocate_pages(
        AllocateType::Address(crate::abi::APP_LOAD_BASE),
        MemoryType::LOADER_DATA,
        paging_setup::APP_REGION_PAGES,
    );
    if app_region.is_err() {
        platform::log_line_fmt(format_args!(
            "Orbita OS: app load region 0x{:x} unavailable — native apps disabled",
            crate::abi::APP_LOAD_BASE
        ));
    }

    #[cfg(target_os = "uefi")]
    if !cfg!(feature = "virtio-rng-probe") {
        if let Some(source) = entropy::initialize() {
            platform::log_line_fmt(format_args!("Orbita OS: TLS entropy from {source}"));
        }
    }

    let battery = boot::battery();
    let (ap_ids, ap_count) = boot::application_processors();
    let installed_memory = boot::installed_memory();
    let trampoline_reserved = uefi_boot::allocate_pages(
        AllocateType::Address(orbita_arch_x86_64::smp_ap::TRAMPOLINE_PHYS as u64),
        MemoryType::LOADER_DATA,
        1,
    ).is_ok();

    let reserve_heap = |pages| {
        uefi_boot::allocate_pages(AllocateType::AnyPages, MemoryType::LOADER_DATA, pages).ok()
    };
    let available = uefi_boot::memory_map(MemoryType::LOADER_DATA).map_or(0, |map| {
        map.entries()
            .filter(|d| matches!(d.ty, MemoryType::CONVENTIONAL | MemoryType::BOOT_SERVICES_DATA | MemoryType::BOOT_SERVICES_CODE))
            .fold(0u64, |sum, d| sum.saturating_add(d.page_count))
    });
    let large_bundle = cfg!(feature = "live-telegram")
        || cfg!(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))
        || (!LIVE_USB && cfg!(feature = "v8-browser") && !cfg!(feature = "installed"));
    let heap = large_bundle.then(|| orbita_mm::try_bundle_boot_heap(available, reserve_heap))
        .flatten().or_else(|| {
            if LIVE_USB {
                orbita_mm::try_live_boot_heap(available, reserve_heap)
            } else {
                try_desktop_boot_heap(available, reserve_heap)
            }
        });
    let (heap_ptr, heap_pages) = heap.unwrap_or_else(|| {
        platform::log_line("Orbita OS: failed to allocate heap pages");
        halt_with_status(Status::OUT_OF_RESOURCES)
    });
    platform::log_line_fmt(format_args!("Orbita OS: heap reserved {heap_pages} pages"));

    let mut firmware_outputs = FirmwareOutputs::empty();
    let framebuffer = gop.as_mut().map(|gop| {
        let framebuffer = firmware_outputs.capture(gop, heap_pages * PAGE_SIZE).unwrap_or_else(|status| {
            platform::log_line("Orbita OS: framebuffer mode unsupported");
            halt_with_status(status)
        });
        println!(
            "Orbita OS: framebuffer {}x{} stride={} bpp={}",
            framebuffer.width, framebuffer.height, framebuffer.stride, framebuffer.bytes_per_pixel * 8
        );
        framebuffer
    });
    let heap_end = (heap_ptr.as_ptr() as usize).saturating_add(heap_pages * PAGE_SIZE);
    let network_dma32 = drivers::reserve_network_dma32(heap_end);
    if USB_INPUT { usb::reserve_dma32(heap_end); }
    drop(gop);
    #[cfg(feature = "live-usb")]
    live::session::identify();
    #[cfg(feature = "live-telegram")]
    if framebuffer.is_some() {
        live::session::source::identify();
    }
    #[cfg(all(feature = "xhci-firmware-probe", not(feature = "live-usb")))]
    let xhci_observation = xhci_firmware::probe_qemu_xhci();

    // Boot services become invalid after this point. We convert every firmware
    // structure we still need into Orbita-owned data before continuing.
    let memory_map = unsafe { uefi_boot::exit_boot_services(Some(UefiMemoryType::LOADER_DATA)) };

    let mut boot_info = match framebuffer {
        Some(fb) => BootInfo::new(PlatformKind::X86_64Uefi, fb),
        None => BootInfo::headless(PlatformKind::X86_64Uefi),
    };
    // ExitBootServices does not switch RSP. The current stack can be in
    // BOOT_SERVICES_DATA, which would otherwise become allocatable RAM.
    let stack_pointer: u64;
    // SAFETY: read the identity-mapped stack pointer without touching memory.
    unsafe { core::arch::asm!("mov {}, rsp", out(reg) stack_pointer, options(nomem, nostack, preserves_flags)) };
    for descriptor in memory_map.entries() {
        let original = map_memory_region(descriptor);
        let region = original.preserve_stack(stack_pointer);
        if original.kind != region.kind {
            platform::log_line_fmt(format_args!("Orbita OS: BSP stack retained at {:#x} ({} pages)",
                region.start.0, descriptor.page_count));
        }
        let _ = boot_info.push_memory_region(region);
    }

    unsafe {
        ALLOCATOR.init(heap_ptr, heap_pages * PAGE_SIZE);
    }
    // Native applications execute from loader-data pages — drop NX.
    abi::disable_nx();

    #[cfg(feature = "desktop-bsp-stack")]
    {
        let boot = || {
            platform::log_line_fmt(format_args!("Orbita OS: dedicated BSP stack active"));
            kernel_main(
                boot_info, &firmware_outputs, battery, heap_pages, installed_memory, app_region.is_ok(), trampoline_reserved, &ap_ids[..ap_count], network_dma32,
                #[cfg(all(feature = "xhci-firmware-probe", not(feature = "live-usb")))]
                xhci_observation,
            )
        };
        // SAFETY: this is the sole BSP handoff after ExitBootServices. Both
        // the loader frame reserved above and the image remain mapped.
        unsafe { orbita_arch_x86_64::bsp_stack::enter(|| boot()) }
    }
    #[cfg(not(feature = "desktop-bsp-stack"))]
    kernel_main(
        boot_info, &firmware_outputs, battery, heap_pages, installed_memory, app_region.is_ok(), trampoline_reserved, &ap_ids[..ap_count], network_dma32,
        #[cfg(all(feature = "xhci-firmware-probe", not(feature = "live-usb")))]
        xhci_observation,
    )
}

fn kernel_main(
    boot_info: BootInfo,
    firmware_outputs: &FirmwareOutputs,
    battery: Option<orbita_mobile::Battery>,
    heap_pages: usize,
    installed_memory: Option<u64>,
    _apps_reserved: bool,
    _trampoline_reserved: bool,
    _ap_ids: &[u8],
    network_dma32: Option<&'static mut [u8]>,
    #[cfg(all(feature = "xhci-firmware-probe", not(feature = "live-usb")))]
    xhci_observation: Option<orbita_hw::xhci_observation::Observation>,
) -> ! {
    abi::set_app_region_reserved(_apps_reserved);
    platform::log_line("Orbita OS: boot services exited");
    let summary = BootSummary::from_boot_info(&boot_info);
    let mut framebuffer = boot_info.framebuffer.map(Framebuffer::new);
    let headless = framebuffer.is_none();
    let fb_mapping = boot_info.framebuffer.map(|fb| (fb.base as u64, fb.size_bytes as u64));
    let mut splash = framebuffer.as_mut().map(|fb| {
        platform::log_line("Orbita OS: GUI desktop build active");
        platform::log_line("Orbita OS: drawing framebuffer scene");
        let mut splash = gui::splash_begin(fb);
        splash.advance(fb, 8);
        platform::log_line("Orbita OS: framebuffer scene ready");
        splash
    });

    let mut frame_allocator = BootstrapFrameAllocator::new(boot_info.memory_regions());
    let mut sample_frames = Vec::new();
    for _ in 0..8 {
        if let Some(frame) = frame_allocator.allocate_frame() {
            sample_frames.push(frame.number());
        }
    }

    let ram_capacity = diagnostics::ram_capacity(installed_memory, summary.usable_memory_bytes);
    let mut heap_text = String::new();
    let _ = write!(
        &mut heap_text,
        "usable={} mapped={} installed={ram_capacity}",
        diagnostics::format_bytes(summary.usable_memory_bytes),
        diagnostics::format_bytes(summary.total_memory_bytes)
    );

    let scratch = memory::boxed_slice(128, 0x3C);
    let scratch_sum: usize = scratch.iter().map(|byte| *byte as usize).sum();

    // std-facade smoke: ordered map + deque + formatting, all on the
    // in-tree heap allocator.
    let mut boot_phases: BTreeMap<&str, u32> = BTreeMap::new();
    boot_phases.insert("runtime", 3);
    boot_phases.insert("memory", 1);
    boot_phases.insert("graphics", 2);
    let mut phase_queue = VecDeque::from(vec![
        String::from("memory"),
        String::from("graphics"),
        String::from("runtime"),
    ]);
    let first_phase = phase_queue.pop_front().unwrap_or_default();
    println!(
        "Orbita OS: std smoke phases={} first={} order={:?}",
        boot_phases.len(),
        first_phase,
        boot_phases.keys().collect::<Vec<_>>()
    );

    let driver_registry = DriverRegistry::new();
    let summary_drivers = driver_registry.summary();
    println!(
        "Orbita OS: driver catalog total={} gpu={} input={} net={} sound={} storage={}",
        summary_drivers.total,
        summary_drivers.gpu,
        summary_drivers.input,
        summary_drivers.net,
        summary_drivers.sound,
        summary_drivers.storage
    );

    // --- Runtime: real cooperative async executor smoke test. ---
    let mut executor = LocalExecutor::new();
    if let (Some(s), Some(fb)) = (&mut splash, &mut framebuffer) { s.advance(fb, 16); }
    let _ = executor.spawn_with_spec(TaskSpec::new("boot-smoke"), orbita_runtime::yield_now());
    executor.run_until_idle();
    println!(
        "Orbita OS: async runtime smoke: tasks={} completed={}",
        executor.len(),
        executor.completed_tasks()
    );

    let pci_inventory = PciInventory::scan();
    #[cfg(target_os = "uefi")]
    if !vm::active() && !entropy::ready() {
        // SAFETY: after ExitBootServices the BSP still exclusively owns
        // all devices. The early heap and MMIO retain their identity map.
        match unsafe { entropy::initialize_pci(&pci_inventory) } {
            Ok(source) => platform::log_line_fmt(format_args!("Orbita OS: TLS entropy from {source}")),
            Err(reason) => {
                platform::log_line_fmt(format_args!("Orbita OS: {reason}"));
                platform::log_line("Orbita OS: no secure entropy, HTTPS disabled");
            }
        }
    }
    #[cfg(all(feature = "xhci-firmware-probe", not(feature = "live-usb")))]
    if let Some(observation) = &xhci_observation {
        let address = observation.address();
        let matches = pci_inventory.devices().iter().any(|device| observation.matches_inventory(device));
        platform::log_line_fmt(format_args!(
            "xhci post-firmware: inventory={} bdf={:04x}:{:02x}:{:02x}.{} (diagnostic only)",
            if matches { "match" } else { "mismatch" },
            address.segment, address.bus, address.device, address.function,
        ));
    }
    let gpu_identity = detect_primary_gpu(&pci_inventory);
    let pci_inventory_lines = build_pci_inventory_report(&pci_inventory, gpu_identity.as_deref());
    for line in &pci_inventory_lines {
        platform::log_line(line);
    }

    // --- Device manager: classify every PCI device, list monitors. ---
    let mut device_manager = DeviceManager::new();
    let mut observations = Vec::new();
    for device in pci_inventory.devices() {
        observations.push(PciObservation {
            bus: device.address.bus,
            device: device.address.device,
            function: device.address.function,
            vendor_id: device.vendor_id.0,
            device_id: device.device_id.0,
            class: device.class_code.class,
            subclass: device.class_code.subclass,
            programming_interface: device.class_code.programming_interface,
        });
    }
    device_manager.observe_all(&observations);
    if !headless {
        device_manager
            .monitors
            .push_firmware(summary.framebuffer_width as u32, summary.framebuffer_height as u32);
        for head in firmware_outputs.heads().skip(1) {
            if let Some(bytes) = head.panel.bytes() {
                let label = orbita_video::edid::capabilities(bytes)
                    .map(|info| info.name).filter(|s| !s.is_empty())
                    .unwrap_or_else(|| String::from("UEFI GOP"));
                device_manager.monitors.push_edid(&label, "UEFI GOP", head.fb.width as u32, head.fb.height as u32, 0);
            } else {
                device_manager.monitors.push_firmware(head.fb.width as u32, head.fb.height as u32);
            }
        }
        if let Some(gpu) = gpu_identity.as_deref() {
            device_manager
                .monitors
                .push_virtual(gpu, summary.framebuffer_width as u32, summary.framebuffer_height as u32);
        }
    }
    for line in &device_manager.report_lines() {
        platform::log_line(line);
    }

    // --- Driver platform: bind registered drivers to discovered devices. ---
    let mut device_probes = drivers::pci_probes(&pci_inventory);
    device_probes.push(orbita_drivers::DeviceProbe::legacy("ps2-keyboard"));
    if LIVE_USB {
        #[cfg(feature = "live-usb-ram-only")]
        println!("Orbita OS: live USB (internal storage disabled; USB profile disabled; RAM-only session)");
        #[cfg(not(feature = "live-usb-ram-only"))]
        println!("Orbita OS: live USB (internal storage disabled; verified USB profile only)");
    }
    #[cfg(all(feature="usb-debug",not(feature="live-usb")))]
    let diagnostic = xhci_observation;
    #[cfg(not(all(feature="usb-debug",not(feature="live-usb"))))]
    let diagnostic = None;
    let (mut driver_manager, bind_report) = drivers::bind_builtin_drivers(
        &device_probes, !LIVE_USB, &pci_inventory, diagnostic, network_dma32,
    );
    drivers::log_bind_report(&bind_report);
    println!(
        "Orbita OS: drivers registered={} bound={} failed={}",
        driver_manager.len(),
        bind_report.bound(),
        bind_report.records.len() - bind_report.bound()
    );

    if let (Some(s), Some(fb)) = (&mut splash, &mut framebuffer) { s.advance(fb, 32); }
    // --- Network stack: loopback and the selected Ethernet controller. ---
    let mut net_stack = NetworkStack::new();
    net_stack.set_fetch_clock(gui::unix_time);
    let mut live_nic = driver_manager
        .by_name_any("ethernet")
        .and_then(|any| any.downcast_mut::<drivers::EthernetDriver>())
        .and_then(|driver| driver.take_nic());
    drivers::ethernet_inventory(&pci_inventory, &bind_report, live_nic.as_ref(), |name, detail| {
        println!("Orbita OS: ethernet PCI {name} · {detail}");
    });
    if let Some(nic) = live_nic.as_mut() {
        LIVE_NIC.store(nic as *mut orbita_hw::network::NetworkDevice, Ordering::Relaxed);
        abi::install_net_transmit(transmit_live_batch);
        abi::install_net_poll(poll_live_network);
        let (vendor, device) = nic.pci_id();
        // Preserve the Q35/e1000 bootstrap address for its early IRQ probe.
        // Physical adapters learn addresses and routes exclusively via DHCP.
        let (ip, gw, prefix) = if net_irq::q35_e1000(&pci_inventory, nic) && nic.link_up() {
            (Ipv4Address::new([10, 0, 2, 15]), Some(Ipv4Address::new([10, 0, 2, 2])), 24)
        } else {
            (Ipv4Address::ZERO, None, 32)
        };
        let status = if nic.link_up() {
            orbita_net::NicStatus::Up { speed_mbps: nic.speed_mbps() }
        } else {
            orbita_net::NicStatus::Down
        };
        net_stack.add_interface(NetworkInterface::from_nic(
            &orbita_net::NicInfo {
                pci_address: String::from(nic.label()),
                driver: NicDriverKind::from_pci(vendor, device),
                mac: orbita_net::MacAddress::new(nic.mac()),
                status,
            },
            ip, gw, prefix,
        ));
        println!("Orbita OS: ethernet selected={} link={} speed_mbps={}",
            nic.label(), nic.link_up(), nic.speed_mbps());
    }
    println!("Orbita OS: {}", net_stack.summary());
    let net_nics = device_manager.count(SystemDeviceKind::Network);
    println!(
        "Orbita OS: network inventory pci_nics={} interfaces={} arp_cache={}",
        net_nics,
        net_stack.interfaces.len(),
        net_stack.arp.len()
    );

    let idt = install_bootstrap_idt();
    // Stage-D portion 3: socket syscalls need the live stack + an echo
    // service on 127.0.0.1:9090 so SDK `TcpStream` apps have a peer.
    abi::install_net_stack(&mut net_stack);
    ECHO_LISTENER.store(net_stack.tcp_listen(9090), core::sync::atomic::Ordering::Relaxed);
    // SAFETY: plain fn pointer, alive for the whole boot.
    abi::TCP_SERVICE.store(tcp_echo_service as *mut (), core::sync::atomic::Ordering::Relaxed);
    // Stage-D portion 2: TCP loopback self-test — full software path
    // (handshake → echo → close) through the real frame/checksum code,
    // no NIC involved.
    {
        let listener = net_stack.tcp_listen(8080);
        match net_stack.tcp_connect(Ipv4Address::LOCALHOST, 8080) {
            Some(client) => {
                net_stack.tcp_pump();
                match net_stack.tcp_accept(listener) {
                    Some(server) => {
                        println!("Orbita OS: tcp loopback connect ok (established)");
                        let echoed = if net_stack.tcp_send(client, b"orbita-tcp-loopback") {
                            net_stack.tcp_pump();
                            let data = net_stack.tcp_take_rx(server);
                            if data.as_slice() == b"orbita-tcp-loopback"
                                && net_stack.tcp_send(server, &data)
                            {
                                net_stack.tcp_pump();
                                net_stack.tcp_take_rx(client)
                            } else {
                                Vec::new()
                            }
                        } else {
                            Vec::new()
                        };
                        if echoed.as_slice() == b"orbita-tcp-loopback" {
                            println!("Orbita OS: tcp loopback echo ok ({} bytes)", echoed.len());
                        } else {
                            println!("Orbita OS: tcp loopback echo FAILED");
                        }
                        net_stack.tcp_close(client);
                        net_stack.tcp_close(server);
                        net_stack.tcp_pump();
                        println!(
                            "Orbita OS: tcp loopback close client={:?} server={:?}",
                            net_stack.tcp_state(client),
                            net_stack.tcp_state(server)
                        );
                    }
                    None => println!("Orbita OS: tcp loopback connect FAILED (no accept)"),
                }
            }
            None => println!("Orbita OS: tcp loopback connect FAILED (no route)"),
        }
        // The loopback fixture must not keep port 8080 reserved.
        net_stack.tcp_release(listener);
    }
    // Stage-A portion 6: kernel/user GDT + TSS (rsp0/IST). Selectors are
    // layout-compatible with the bootstrap IDT (0x08), so installing the
    // GDT right after the IDT keeps every existing entry valid.
    let gdt = orbita_arch_x86_64::gdt::install_kernel_gdt();
    // SAFETY: firmware has relinquished the CPU. No application or AP can
    // observe the selection until the gates and AP startup have run.
    let vectors = unsafe {
        orbita_arch_x86_64::vector_state::initialize(cfg!(feature = "test-avx"))
    };
    platform::log_line_fmt(format_args!(
        "Orbita OS: user vector state avx={} avx2={} xcr0={}",
        vectors.avx, vectors.avx2, if vectors.avx { "7" } else { "off" }
    ));
    // Stage-A portion 7: the syscall gate serves ABI v2 for both ring-0
    // and ring-3 execution; the kernel dispatcher owns the ops.
    orbita_arch_x86_64::syscall::install_syscall_gate();
    orbita_arch_x86_64::syscall::set_dispatcher(Some(abi::syscall_entry));
    register_handler(TIMER_VECTOR, on_timer_irq);
    register_handler(KEYBOARD_VECTOR, on_keyboard_irq);
    let interrupt_bootstrap = if vm::active() {
        orbita_hw::InterruptBootstrap::polled(KEYBOARD_VECTOR)
    } else {
        bootstrap_interrupts(probe_local_apic(), KEYBOARD_VECTOR)
    };
    let local_apic = interrupt_bootstrap.local_apic;
    println!(
        "Orbita OS: apic present={} enabled={} x2apic={} bsp={} base=0x{:x}",
        local_apic.present,
        local_apic.enabled,
        local_apic.x2apic,
        local_apic.bootstrap_processor,
        local_apic.physical_base
    );
    println!(
        "Orbita OS: idt installed vectors={} timer_vector={} keyboard_vector={} spurious_vector={} fault_handlers={:?}",
        idt.vectors_installed,
        idt.timer_vector,
        idt.keyboard_vector,
        idt.spurious_vector,
        idt.fault_vectors
    );
    println!(
        "Orbita OS: gdt installed selectors={} tss=0x{:x} rsp0=0x{:x} user_cs=0x{:x}",
        gdt.selectors,
        gdt.tss_address,
        gdt.rsp0,
        orbita_arch_x86_64::gdt::USER_CODE64_SELECTOR
    );
    println!(
        "Orbita OS: ioapic base=0x{:x} redirs={} keyboard_irq_line={} keyboard_vector={} masked={}",
        interrupt_bootstrap.io_apic.physical_base,
        interrupt_bootstrap.io_apic.max_redirection_entries,
        interrupt_bootstrap.keyboard_route.line.0,
        interrupt_bootstrap.keyboard_route.vector,
        interrupt_bootstrap.keyboard_route.masked
    );

    let smp = probe_smp();
    let started_cpus_at_entry = orbita_arch_x86_64::smp_ap::online_cores();
    let package_capacity = smp.package_apic_id_capacity.map(|n| n.get());
    let capacity_label = package_capacity.map_or_else(|| String::from("unknown"), |n| format!("{n}"));
    println!(
        "Orbita OS: smp started_cpus={} package_apic_id_capacity={} initial_apic_id={} htt_flag={}",
        started_cpus_at_entry, capacity_label, smp.initial_apic_id, smp.htt_flag
    );
    // Real AP bring-up: wake the other cores via INIT-SIPI-SIPI now that
    // the local APIC is enabled.
    unsafe {
        orbita_arch_x86_64::smp_ap::AP_DEBUG2 = Some(|svr, esr| {
            println!("Orbita OS: lapic svr=0x{:x} esr=0x{:x}", svr as u32, esr as u32);
        });
    }

    if let (Some(s), Some(fb)) = (&mut splash, &mut framebuffer) { s.advance(fb, 40); }
    let timer_plan = bootstrap_plan();
    gui::init_clock();
    // Do not sum MMIO or pretend that the kernel heap is installed RAM.
    let ram = if let Some(bytes) = installed_memory {
        format!("ram_kib={}", bytes / 1024)
    } else {
        format!("usable_kib={}", summary.usable_memory_bytes / 1024)
    };
    let update_os_summary = |cpus: u32| {
        abi::set_os_summary(format!(
            "Orbita OS 0.1.0 x86_64-uefi | renderer={} | cpus={} | heap_pages={} | {ram}",
            if headless { "none" } else { "software-framebuffer" }, cpus, heap_pages
        ));
    };
    update_os_summary(started_cpus_at_entry);
    let lapic_timer = prepare_lapic_timer(&local_apic, TIMER_VECTOR);
    if lapic_timer.configured {
        // SAFETY: the xAPIC MMIO page is identity-mapped by the kernel and user CR3.
        unsafe { orbita_arch_x86_64::user_timer::configure(local_apic.physical_base, TIMER_VECTOR) };
    }
    if lapic_timer.configured {
        if let Some(nic) = live_nic.as_mut() {
            net_irq::init(&pci_inventory, interrupt_bootstrap.io_apic, smp.initial_apic_id,
                          nic, &mut net_stack);
        }
    }
    // Both paths must have installed the kernel identity map before this
    // one-shot handoff. The USB path never opens a system volume.
    let start_workers = || {
        if !_trampoline_reserved || !lapic_timer.configured || !persistent_conf_flag("smp") {
            return;
        }
        // SAFETY: firmware reserved the trampoline and supplied the AP destinations.
        let started = unsafe { orbita_arch_x86_64::smp_ap::bring_up_aps(
            _ap_ids, local_apic.physical_base,
        ) };
        println!(
            "Orbita OS: smp AP bring-up started_cpus={started} firmware_aps={}", _ap_ids.len()
        );
        update_os_summary(started);
        if started > 1 {
            let report = orbita_arch_x86_64::smp_ap::parallel_self_test();
            println!(
                "Orbita OS: smp parallel self-test workers={} completed={} foreign_cpus={} checksum_ok={}",
                report.workers, report.completed, report.foreign_cpus, report.checksum_ok
            );
        }
    };
    let timer_dispatch_smoke = dispatch(TIMER_VECTOR);
    println!(
        "Orbita OS: timer source={} quantum_hz={} preemptive_ready={}",
        timer_plan.source,
        timer_plan.quantum_hz,
        timer_plan.preemptive_ready
    );
    println!(
        "Orbita OS: lapic timer configured={} vector={} initial_count={} masked={} dispatch_smoke={}",
        lapic_timer.configured,
        lapic_timer.vector,
        lapic_timer.initial_count,
        lapic_timer.masked,
        timer_dispatch_smoke
    );

    let fs_caps = FsCapabilities {
        block_size: BlockSize(4096),
        features: NEBULAFS_FEATURES,
    };
    println!(
        "Orbita OS: nebulafs block_size={} features={}",
        fs_caps.block_size.0,
        fs_caps.features.len()
    );

    let mut fs_runtime = FilesystemRuntime::new();
    let ramdisk = BootstrapRamDisk::new(BlockSize(4096), 256);
    let mount_descriptor = FsMountDescriptor::new(
        VolumeId(0x0B17_AF5_0001),
        FsLayout {
            partition: FsPartition {
                volume: VolumeId(0x0B17_AF5_0001),
                superblock: BlockAddress(1),
                inode_table: BlockAddress(8),
                journal_start: BlockAddress(128),
            },
            capacity_blocks: ramdisk.geometry().block_count,
            reserved: SpaceReservation {
                data_blocks: 64,
                metadata_blocks: 16,
            },
            capabilities: fs_caps,
        },
    );
    let (mounted_volume, mounted_flag, replay_required) = {
        let mounted = fs_runtime.mount(mount_descriptor, &ramdisk).unwrap_or_else(|_| {
            platform::log_line("Orbita OS: nebulafs mount failed");
            platform::halt_forever()
        });
        (
            mounted.descriptor.volume.0,
            mounted.mounted,
            mounted.replay_required,
        )
    };
    let runtime_mounts = fs_runtime.len();
    let volume_space = VolumeSpaceStats::from_layout(ramdisk.geometry(), mount_descriptor.layout);
    println!(
        "Orbita OS: nebulafs mounted volume={} mounted={} replay_required={} runtime_mounts={}",
        mounted_volume,
        mounted_flag,
        replay_required,
        runtime_mounts
    );
    println!(
        "Orbita OS: nebulafs capacity={} free={} used={}%",
        diagnostics::format_bytes(volume_space.total_bytes()),
        diagnostics::format_bytes(volume_space.available_bytes()),
        volume_space.used_percent()
    );

    platform::log_line(if headless { "Orbita OS: memory initialized" }
        else { "Orbita OS: memory and graphics initialized" });
    platform::log_line(&heap_text);
    platform::log_line("Orbita OS: first usable frames:");
    for frame in sample_frames {
        let mut line = String::new();
        let _ = write!(&mut line, "  frame #{frame}");
        platform::log_line(&line);
    }
    let mut line = String::new();
    let _ = write!(&mut line, "  scratch checksum={scratch_sum}");
    platform::log_line(&line);

    let mut shell_fs = MemoryVolume::new(
        VolumeId(0x0B17_AF5_1001),
        BlockSize(4096),
        262_144,
        fs_caps,
    );
    seed_shell_volume(&mut shell_fs).unwrap_or_else(|err| {
        let mut message = String::new();
        let _ = write!(&mut message, "Orbita OS: memory volume seed failed: {:?}", err);
        platform::log_line(&message);
        platform::halt_forever()
    });
    seed_runtime_inventory(&mut shell_fs, &pci_inventory, gpu_identity.as_deref()).unwrap_or_else(|err| {
        let mut message = String::new();
        let _ = write!(
            &mut message,
            "Orbita OS: runtime inventory seed failed: {:?}",
            err
        );
        platform::log_line(&message);
        platform::halt_forever()
    });

    if let (Some(s), Some(fb)) = (&mut splash, &mut framebuffer) { s.advance(fb, 49); }
    let mut console = BootConsole::new();
    let linux_services = abi::linux_window::install(heap_pages * PAGE_SIZE);

    let mut persistent_fs: Option<(OrbitaDiskFs, SystemDisk, String)> = None;
    #[cfg(feature = "live-usb")]
    let orbita_disk: Option<SystemDisk> = None;
    #[cfg(not(feature = "live-usb"))]
    let orbita_disk = driver_manager
        .by_name_any("ahci-storage")
        .and_then(|any| any.downcast_mut::<drivers::AhciStorageDriver>())
        .and_then(|driver| driver.take_disk());
    let orbita_disk = if vm::active() && !LIVE_USB && !cfg!(feature = "installed") {
        Some(SystemDisk::OrbitaVm)
    } else {
        orbita_disk
    };
    // Standard VM images use the second AHCI disk as the ESP transport.
    // Setup payloads use read-only bytes compiled into each EFI application.
    #[cfg(not(any(feature = "live-usb", feature = "installed")))]
    let package_device = driver_manager
        .by_name_any("ahci-storage")
        .and_then(|any| any.downcast_mut::<drivers::AhciStorageDriver>())
        .and_then(|driver| driver.take_esp_disk())
        .map(boot::packages::Packages::from_boot);
    #[cfg(any(feature = "live-usb", feature = "installed"))]
    let package_device = Some(boot::packages::Packages::new(live::EmbeddedPackages::new()));
    // Keep the result through xHCI initialization. An embedded profile
    // must not be replaced by a second launch source on the USB drive.
    let mut desktop_package = false;
    if let Some(source_disk) = package_device {
        let mut esp = source_disk.clone();
        let esp = &mut esp as &mut dyn orbita_fs::diskfs::SectorDevice;
        match orbita_fs::fat::FatVolume::mount(esp) {
            Ok(mut fat) => {
                if let (Some(s), Some(fb)) = (&mut splash, &mut framebuffer) { s.advance(fb, 55); }
                println!("Orbita OS: esp fat mounted kind={:?}", fat.kind());
                #[cfg(all(feature = "test-source-desktop", not(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))))]
                match source_disk.attach_desktop(&mut shell_fs, &mut fat) {
                    Ok(count) => println!("desktop-volume: programs={count} deferred=true"),
                    Err(error) => println!("desktop-volume: unavailable {error:?}"),
                }
                if let Ok(entries) = fat.list_dir("/pkg") {
                    let _ = shell_fs.create_dir_all("/pkg");
                    let mut staged = 0usize;
                    for (index, entry) in entries.iter().enumerate() {
                        if let (Some(s), Some(fb)) = (&mut splash, &mut framebuffer) { s.advance(fb, 56 + 17 * index / entries.len()); }
                        if entry.is_dir {
                            continue;
                        }
                        let target = alloc::format!("/pkg/{}", entry.name);
                        // An old comparison disk must not opt a normal
                        // kernel into a second process-launch mechanism.
                        if target.eq_ignore_ascii_case("/pkg/elf.orbpkg") {
                            continue;
                        }
                        // Directory metadata suffices to offer an installed
                        // application. Never stage its payload or start a job
                        // just because the user reached the desktop.
                        if target.eq_ignore_ascii_case(orbita_linux_abi::profile::PACKAGE) {
                            desktop_package = !headless && linux_services
                                && crate::ALLOCATOR.stats().free_bytes >= (entry.size as usize).saturating_add(100 << 20);
                            if !desktop_package && !headless {
                                platform::log_line("linux: insufficient heap for optional desktop volume");
                            }
                            continue;
                        }
                        // A command in the catalog needs an inode, not its payload.
                        // A first open shares the original version with the process.
                        if entry.name.rsplit_once('.').is_some_and(|(_, ext)| {
                            ext.eq_ignore_ascii_case("orbimg") || ext.eq_ignore_ascii_case("exe")
                        }) {
                            match source_disk.attach(&mut shell_fs, &target, entry) {
                                Ok(()) => staged += 1,
                                Err(e) => println!("Orbita OS: package attach failed {target}: {e:?}"),
                            }
                            continue;
                        }
                        let bytes = match fat.read_file(&target) {
                            Ok(bytes) => bytes,
                            Err(e) => {
                                println!("Orbita OS: package read failed {target} ({} bytes): {e:?}", entry.size);
                                continue;
                            }
                        };
                        // Keep a single immutable allocation from FAT to the
                        // installed app. Independent inodes detach on write.
                        let bytes = alloc::sync::Arc::new(bytes);
                        // Pin only a package actually staged from this boot
                        // transport. Do not look it up later via a mutable path.
                        let paint = (!headless && entry.name == "paint.orbpkg")
                            .then(|| bytes.clone());
                        match shell_fs.install_version(&target, bytes) {
                            Ok(()) => {
                                if let Some(raw) = paint {
                                    abi::pin_paint(&raw);
                                }
                                staged += 1;
                            }
                            Err(e) => println!("Orbita OS: package import failed {target}: {e:?}"),
                        }
                    }
                    let source = if LIVE_USB { "embedded live image" }
                        else if cfg!(feature = "installed") { "embedded system image" }
                        else { "esp" };
                    #[cfg(feature = "v8-runtime")]
                    if !headless {
                        // Pin the trusted engine before mutable autorun.
                        // A second probe of the same version could reread it.
                        abi::script::pin(&shell_fs);
                    }
                    println!("Orbita OS: pkg delivery staged {staged} bundle(s) from {source}");

                    // Auto-install + run demo bundles marked auto=1 in
                    // their manifest (proves the whole native pipeline
                    // boots-headless: build -> /pkg -> install -> exec).
                    if let Ok(entries) = shell_fs.list_path("/pkg") {
                        let count = entries.entries.len();
                        for (index, entry) in entries.entries.into_iter().enumerate() {
                            if let (Some(s), Some(fb)) = (&mut splash, &mut framebuffer) { s.advance(fb, 73 + 9 * index / count); }
                            // Auxiliary archives are data. Never consider them for autorun.
                            if !entry.name.ends_with(".orbpkg") {
                                continue;
                            }
                            let path = alloc::format!("/pkg/{}", entry.name);
                            let Ok(bytes) = shell_fs.file_version(&path) else {
                                println!("Orbita OS: autorun skip {path}: unreadable");
                                continue;
                            };
                            println!("Orbita OS: autorun candidate {path} ({} bytes)", bytes.len());
                            let Ok(binary) = orbita_process::OrbExec::parse_version(&bytes) else {
                                println!(
                                    "Orbita OS: autorun skip {path}: parse failed magic={:?} hdr={:02x?}",
                                    &bytes.get(..8),
                                    &bytes.get(8..24).map(|s| s.to_vec()).unwrap_or_default()
                                );
                                continue;
                            };
                            println!("Orbita OS: autorun parsed {} auto={:?}", binary.name(), binary.manifest().get("auto"));
                            // Live uses the same package paths as pkg install/remove.
                            // Desktop-only packages must be staged even without auto=1.
                            let _ = shell_fs.create_dir_all("/apps");
                            let target = if LIVE_USB || headless {
                                let Some(stem) = entry.name.strip_suffix(".orbpkg") else { continue };
                                alloc::format!("/apps/{stem}.orbexec")
                            } else {
                                alloc::format!("/apps/{}", entry.name)
                            };
                            if shell_fs.install_version(&target, bytes).is_err() {
                                println!("Orbita OS: package staging failed {target}");
                                continue;
                            }
                            // Never autorun a live package with kernel privileges.
                            if LIVE_USB || headless || !binary.manifest().get("auto").is_some_and(|v| v == "1") {
                                continue;
                            }
                            let setuid = binary.manifest().get("setuid")
                                .and_then(|value| value.parse::<u32>().ok());
                            let setgid = binary.manifest().get("setgid")
                                .and_then(|value| value.parse::<u32>().ok());
                            if setuid.is_some() || setgid.is_some() {
                                let _ = shell_fs.set_owner_path(
                                    &target, setuid.unwrap_or(0), setgid.unwrap_or(0),
                                );
                                let mut mode = 0o755u16;
                                if setuid.is_some() { mode |= 0o4000; }
                                if setgid.is_some() { mode |= 0o2000; }
                                let _ = shell_fs.set_permissions_path(
                                    &target, orbita_fs::InodePermissions(mode),
                                );
                            }
                            if let Some(caps) = binary.manifest().get("caps") {
                                let permitted = u64::from_str_radix(
                                    caps.trim_start_matches("0x"), 16,
                                ).unwrap_or(0);
                                let inheritable = binary.manifest()
                                    .get("caps_inheritable")
                                    .map(|value| u64::from_str_radix(
                                        value.trim_start_matches("0x"), 16,
                                    ).unwrap_or(0))
                                    .unwrap_or(0);
                                let effective = binary.manifest()
                                    .get("caps_effective")
                                    .is_some_and(|value| value == "1");
                                let _ = shell_fs.set_capability_sets_path(
                                    &target,
                                    orbita_fs::FileCapabilitySets {
                                        permitted,
                                        inheritable,
                                        effective,
                                    },
                                );
                            }
                            if binary.manifest().get("requires").is_some_and(|s| s == "ring3") {
                                continue;
                            }
                            let net_info = net_stack.summary();
                            let Ok(mut startup) = orbita_process::startup::Startup::new(binary.name(), [], [("PWD", "/")]) else { continue };
                            let sets = shell_fs.capability_sets_path(&target).unwrap_or(
                                orbita_fs::FileCapabilitySets { permitted: 0, inheritable: 0, effective: false },
                            );
                            let metadata = shell_fs.stat_path(&target).ok();
                            let mode = metadata.as_ref().map_or(0, |m| u32::from(m.permissions.0));
                            let privileged = mode & 0o6000 != 0
                                || sets.permitted != 0 || sets.inheritable != 0;
                            if let Some(metadata) = metadata {
                                startup.apply_setid(metadata.uid, metadata.gid, mode);
                            }
                            startup.apply_exec_capabilities(
                                sets.permitted, sets.inheritable, sets.effective, privileged,
                            );
                        match abi::exec_native(&mut shell_fs, net_info, binary.payload(), false, startup) {
                                Ok(run) => println!(
                                    "Orbita OS: autorun {} exit={}",
                                    binary.name(),
                                    run.code
                                ),
                                Err(err) => println!("Orbita OS: autorun failed: {err}"),
                            }
                        }
                    }
                    println!("Orbita OS: autorun loop done");
                }
            }
            Err(err) => {
                let mut sector = [0u8; 512];
                if orbita_fs::diskfs::SectorDevice::read_sector(esp, 0, &mut sector) {
                    println!(
                        "Orbita OS: esp fat mount failed: {err:?} bps={} spc={} reserved={} fats={} rootents={} fat16={} fstype={}",
                        u16::from_le_bytes([sector[11], sector[12]]),
                        sector[13],
                        u16::from_le_bytes([sector[14], sector[15]]),
                        sector[16],
                        u16::from_le_bytes([sector[17], sector[18]]),
                        u16::from_le_bytes([sector[22], sector[23]]),
                        String::from_utf8_lossy(&sector[54..62])
                    );
                } else {
                    println!("Orbita OS: esp fat mount failed: {err:?} (sector read failed too)");
                }
            }
        }
        if desktop_package {
            // Share the original device. Subsequent storage enumeration
            // cannot redirect a launch to a different medium.
            abi::linux_window::register(source_disk, orbita_linux_abi::profile::PACKAGE, || false);
        }
    }
    if !LIVE_USB {
        println!("Orbita OS: init persistent disk");
    }
    use orbita_ui::input::session_layouts::SessionLayouts;
    #[cfg(all(any(feature = "keyboard-candidate-probe", feature = "keyboard-installed-menu"), not(feature = "live-usb")))]
    let mut session_layout = SessionLayouts::default();
    #[cfg(not(all(any(feature = "keyboard-candidate-probe", feature = "keyboard-installed-menu"), not(feature = "live-usb"))))]
    let session_layout = SessionLayouts::default();
    match orbita_disk.and_then(init_persistent_disk) {
        Some((mut diskfs, mut disk, boots)) => {
            seed_system_layout(&mut diskfs, &mut disk);
            #[cfg(all(feature = "keyboard-candidate-probe", not(feature = "live-usb"), not(feature = "keyboard-installed-persist")))]
            if let Some(candidate) = keyboard_candidate::probe(&diskfs, &mut disk) {
                session_layout = SessionLayouts::from_candidate(candidate);
            }
            #[cfg(all(feature = "keyboard-installed-probe", not(feature = "live-usb")))]
            {
                let verified = keyboard_installed::probe(&diskfs, &mut disk);
                #[cfg(feature = "keyboard-installed-menu")]
                if let Some(mut verified) = verified.filter(|set| !set.entries().is_empty()) {
                    // Discard the on-disk requested selection: this pilot
                    // exposes choices, never silently changes boot input.
                    verified.use_builtin();
                    #[cfg(feature = "keyboard-installed-persist")]
                    keyboard_installed::restore_choice(&diskfs, &mut disk, &mut verified);
                    session_layout = verified;
                }
                #[cfg(not(feature = "keyboard-installed-menu"))]
                let _ = verified;
            }

            // Load the REAL configuration from disk and apply it live.
            let conf_text = String::from_utf8(
                diskfs.read_file(&mut disk, ORBITA_CONF).unwrap_or_default(),
            )
            .unwrap_or_default();
            let conf_text = if conf_text.is_empty() {
                String::from(orbita_conf_default())
            } else {
                conf_text
            };
            apply_orbita_conf(&conf_text, &mut console, &mut shell_fs);
            // The test profile is boot-only and never stored by Live USB.
            use orbita_net::isolated_link::VmLinkRole;
            match VmLinkRole::parse_config(&conf_text) {
                Ok(Some(role)) if net_stack.configure_vm_link(role) => {
                    println!("Orbita OS: VM link role={} ip={}/24 gateway=none dhcp=off",
                        role.key(), role.address().text());
                }
                Ok(Some(role)) => println!("Orbita OS: VM link role={} inactive: requires one active NIC before DHCP", role.key()),
                Ok(None) => {}
                Err(error) => println!("Orbita OS: VM link ignored: {error:?}"),
            }
            abi::progress_boot_network(&mut net_stack);
            if let Some(value) = diskfs.read_file_limited(&mut disk, appearance::PATH, appearance::FILE_SIZE)
                .and_then(|bytes| appearance::restore(&bytes))
            {
                appearance::publish(value);
            }
            let kind = disk.medium();
            println!(
                "Orbita OS: orbitafs medium={} capacity={} used={} ({}.{:02}%) boots={boots} files={} dirs={}",
                kind,
                diagnostics::format_bytes(diskfs.capacity_bytes()),
                diagnostics::format_bytes(diskfs.used_bytes()),
                diskfs.usage_percent_hundredths() / 100,
                diskfs.usage_percent_hundredths() % 100,
                diskfs.file_count(),
                diskfs.dir_count()
            );
            if let Some(bin) = diskfs.list_dir("/bin") {
                println!("Orbita OS: /bin: {}", bin.join(" "));
            }
            if let Some(lib) = diskfs.list_dir("/lib") {
                println!("Orbita OS: /lib: {}", lib.join(" "));
            }
            if let Some(boot) = diskfs.list_dir("/boot") {
                println!("Orbita OS: /boot: {}", boot.join(" "));
            }
            println!("Orbita OS: config from disk: hostname={}", console.hostname);
            persistent_fs = Some((diskfs, disk, conf_text));
        }
        None => {
            println!("Orbita OS: persistent disk unavailable");
            // A missing profile must never boot an unlocked guest desktop.
            if cfg!(feature = "installed") && !LIVE_USB {
                platform::log_line("Orbita OS: installed system needs its verified data volume");
                platform::halt_forever();
            }
            apply_orbita_conf(orbita_conf_default(), &mut console, &mut shell_fs);
        }
    }

    // Paging and SMP are platform services, also needed for a diskless desktop
    // and the phone. Only the source of the configuration depends on storage.
    let conf_text = persistent_fs
        .as_ref()
        .map(|(_, _, text)| text.as_str())
        .unwrap_or_else(|| orbita_conf_default());
    if !LIVE_USB {
        // Verify the frame supply and mapper before touching CR3.
        paging_setup::maybe_run_dry_run(
            &mut frame_allocator,
            boot_info.memory_regions(),
            conf_text,
            1 << 30, // dry-run covers low 1 GiB
        );
    }
    // Stage-A portion 4: switch CR3 to the kernel identity map.
    let switched = paging_setup::maybe_switch_cr3(
        &mut frame_allocator,
        boot_info.memory_regions(),
        fb_mapping,
        &{
            // 64-битные BAR'ы (virtio-gpu/virtio-input) могут лежать
            // выше 4 ГиБ, вне карты памяти UEFI — отображаем явно.
            let mut extra = if vm::active() { alloc::vec::Vec::new() } else {
                alloc::vec![(local_apic.physical_base, 0x1000), (0xFEC0_0000, 0x1000)]
            };
            for head in firmware_outputs.heads().skip(1) {
                extra.push((head.fb.base as u64, head.fb.size_bytes as u64));
            }
            for dev in pci_inventory.devices() {
                if let Some(region) = orbita_hw::virtio_gpu::venus::shared_window(dev) {
                    extra.push(region);
                }
                for bar in dev.bars.iter().flatten() {
                    // Размер BAR инвентаризация не измеряет (size=0):
                    // берём окно 2 МиБ — регистры virtio занимают 16 КиБ.
                    if bar.base >= 0x1_0000_0000 {
                        extra.push((bar.base, bar.size.max(0x20_0000)));
                    }
                }
            }
            extra
        },
        conf_text,
    );
    if switched { start_workers(); }
    // USB input requires the identity mappings for MMIO and DMA. It does
    // not depend on reserving application memory or entering user mode.
    if USB_INPUT && (LIVE_USB || !headless) {
        if switched {
            usb::init(&pci_inventory);
            #[cfg(any(feature = "test-source-desktop-usb", feature = "desktop-usb-files"))]
            if linux_services && _apps_reserved && !headless {
                match boot::packages::desktop::attach(&mut shell_fs) {
                    Ok(count) => println!("desktop-volume: programs={count} deferred=true"),
                    Err(error) => println!("desktop-volume: unavailable {error}"),
                }
            }
        } else {
            println!("usb: xHCI skipped (kernel MMIO mappings unavailable)");
        }
    }
    #[cfg(feature = "live-telegram")]
    if !desktop_package && !headless {
        live::desktop::register(heap_pages * PAGE_SIZE, switched && linux_services);
    }
    if _apps_reserved {
        if !LIVE_USB {
            paging_setup::maybe_ring3_selftest(&mut frame_allocator, conf_text, switched);
        }
        #[cfg(feature = "live-usb")]
        if switched && paging_setup::prepare_live_apps(&mut frame_allocator) {
            println!("Orbita OS: live native applications ready (ring 3 only)");
        } else {
            println!("Orbita OS: live native applications disabled (ring 3 unavailable)");
        }
    }

    // Stage-1 process-model enabler: hand the unused physical frames
    // to the persistent allocator before ring-3 applications run.
    let (region_index, next_addr) = frame_allocator.cursor();
    orbita_mm::init_persistent_frames(boot_info.memory_regions(), region_index, next_addr);
    let (free_frames, allocated_frames) = orbita_mm::persistent_frame_stats();
    let process_slots = orbita_process::ProcessTable::new(16);
    println!(
        "Orbita OS: frame allocator ready (region={region_index} next=0x{next_addr:x} free_list={free_frames} allocated={allocated_frames} process_slots={})",
        process_slots.capacity()
    );
    // Stage-A portion 7: re-run every installed app as a ring-3
    // user process (the first autorun pass ran on ring 0 before
    // the kernel tables existed). Proves `run` isolation per boot.
    if persistent_fs.is_some() && !headless && _apps_reserved && switched && config::wants_apps_ring3(conf_text) {
        if let Ok(apps) = shell_fs.list_path("/apps") {
            for entry in apps.entries {
                let path = alloc::format!("/apps/{}", entry.name);
                let Ok(bytes) = shell_fs.file_version(&path) else {
                    continue;
                };
                let Ok(binary) = orbita_process::OrbExec::parse_version(&bytes) else {
                    continue;
                };
                if binary.manifest().get("auto").map(|v| v == "1") != Some(true) {
                    continue;
                }
                let net_info = net_stack.summary();
                let Ok(mut startup) = orbita_process::startup::Startup::new(binary.name(), [], [("PWD", "/")]) else { continue };
                let sets = shell_fs.capability_sets_path(&path).unwrap_or(
                    orbita_fs::FileCapabilitySets { permitted: 0, inheritable: 0, effective: false },
                );
                let metadata = shell_fs.stat_path(&path).ok();
                let mode = metadata.as_ref().map_or(0, |m| u32::from(m.permissions.0));
                let privileged = mode & 0o6000 != 0
                    || sets.permitted != 0 || sets.inheritable != 0;
                if let Some(metadata) = metadata {
                    startup.apply_setid(metadata.uid, metadata.gid, mode);
                }
                startup.apply_exec_capabilities(
                    sets.permitted, sets.inheritable, sets.effective, privileged,
                );
                match abi::exec_native(&mut shell_fs, net_info, binary.payload(), true, startup) {
                    Ok(run) => println!(
                        "Orbita OS: autorun3 {} exit={} ring3",
                        binary.name(),
                        run.code
                    ),
                    Err(err) => println!("Orbita OS: autorun3 {} failed: {err}", binary.name()),
                }
            }
        }
    }

    let started_cpus = orbita_arch_x86_64::smp_ap::online_cores();

    // ------------------------------------------------------------------
    // Compile the shell into an ORBEXEC binary BY OS RULES, install it
    // into the filesystem and spawn it as a real root process with
    // stdin/stdout/stderr — the console becomes its terminal.
    // ------------------------------------------------------------------
    let shell_binary = OrbExecBuilder::new("orbita-shell", "shell_main")
        .with_root()
        .manifest_line("commands=help,ls,cat,write,env,apps,launch,pkg,apt,sh,server")
        .manifest_line(if headless { "terminal=serial-console" } else { "terminal=framebuffer-console" })
        .payload(b"orbita shell service payload v1\n")
        .build();
    if let Some((diskfs, disk, _)) = persistent_fs.as_mut() {
        if diskfs.write_file(disk, "/bin/orbita-shell.orbexec", &shell_binary) {
            println!("Orbita OS: compiled /bin/orbita-shell.orbexec ({} bytes)", shell_binary.len());
        }
    }
    let _ = shell_fs.create_file_path("/bin/orbita-shell.orbexec", &shell_binary);
    let mut process_engine = Some(ProcessEngine::new());
    let shell_exec = orbita_process::OrbExec::parse(&shell_binary).expect("valid orbexec");
    if let (Some(s), Some(fb)) = (&mut splash, &mut framebuffer) { s.advance(fb, 89); }
    let shell_pid = process_engine.as_mut().unwrap().spawn(shell_exec).expect("spawn shell");
    if let Some(process) = process_engine.as_ref().unwrap().process(shell_pid) {
        println!(
            "Orbita OS: process spawned name={} pid={} uid={} cpu={} fds=stdin,stdout,stderr",
            process.name(),
            process.pid().0,
            process.privileges().label(),
            process.cpu_affinity
        );
    }

    // Make the shell filesystem-real: mount the persistent volume into
    // the RAM workspace so ls/cat/write operate on on-disk state.
    if let Some((diskfs, disk, _)) = persistent_fs.as_mut() {
        load_persistent_into_ram(diskfs, disk, &mut shell_fs);
        let entries = diskfs.list_dir("/bin").map(|v| v.len()).unwrap_or(0);
        println!("Orbita OS: vfs bridge up, /bin visible to shell ({} entries)", entries);
        // Scripting-language demo (docs/scripting.md): /etc/demo.sh runs
        // with the same commands as the interactive shell — proves
        // if/for/test/&& in the live OS on every boot.
        struct ScriptEcho<'a>(&'a mut BootConsole);
        impl orbita_shell::ShellOutput for ScriptEcho<'_> {
            fn write_line(&mut self, line: &str) {
                println!("{line}");
                self.0.push_line(line);
            }
            fn set_status(&mut self, status: &str) {
                self.0.set_status(status);
            }
            fn clear(&mut self) {
                self.0.clear();
            }
        }
        let script_runtime = orbita_shell::ShellRuntime::new();
        let mut script_env = orbita_shell::ShellEnvironment::new(
            orbita_shell::ShellSystemInfo::new("orbita", "demo", "", "", 1),
        );
        let mut script_host = orbita_shell::NoopShellHost;
        let mut script_output = ScriptEcho(&mut console);
        script_runtime.execute_line(
            &mut script_env,
            &mut shell_fs,
            &mut script_output,
            &mut script_host,
            "sh /etc/demo.sh",
        );
    }

    // Seeded and restored documents retain their original dates. Live writes
    // use the calibrated desktop epoch without polling the RTC on every I/O.
    shell_fs.set_file_clock(abi::foreign::file_clock);
    console.push_line("Orbita Console ready.");
    console.push_line("Type help to see available commands.");
    console.push_line("Commands: help, ls, cat, pipes, redirects, env, apps, launch <app-id>, sh /etc/profile.sh.");
    console.push_line("Linux-like installs: pkg install python3 nodejs rust build-essential  |  apt install python3 nodejs rust build-essential");
    console.push_line("Desktop shortcuts: Tab cycles apps, F1..F4 launch terminal/files/settings/monitor.");
    console.push_line("Pointer shortcuts: arrows move cursor, alt activates hovered surface.");
    for line in &pci_inventory_lines {
        console.push_line(line);
    }
    // The ps2-keyboard driver bound during the driver-platform pass; the
    // console only reflects its state here.
    if driver_manager.by_name("ps2-keyboard").is_some() {
        console.set_status("keyboard: ps/2 polling active");
    } else {
        console.set_status("keyboard: ps/2 unavailable");
    }

    let shell_runtime = ShellRuntime::new();
    let mut shell_env = ShellEnvironment::new(ShellSystemInfo::new(
        "Orbita OS x86_64-uefi",
        if headless { "headless" } else { gpu_identity.as_deref().unwrap_or("UEFI GOP framebuffer") },
        format!(
            "memory usable={} installed={ram_capacity}",
            diagnostics::format_bytes(summary.usable_memory_bytes)
        ),
        format!("{}x{}", summary.framebuffer_width, summary.framebuffer_height),
        started_cpus,
    ));
    let Some(mut framebuffer) = framebuffer else {
        server::run(&mut shell_fs, &mut shell_env, &mut process_engine, &mut net_stack,
                    &mut live_nic, &mut persistent_fs);
    };
    let mut keyboard = Ps2KeyboardDecoder::new();
    let mut splash = splash.expect("display has a boot splash");
    splash.advance(&mut framebuffer, 92);
    let mut workspace = DesktopWorkspaceState::new();
    if let Some((_, _, conf)) = persistent_fs.as_ref() {
        workspace.set_graphics_backend(config::preferred_graphics_backend(conf));
    }
    let mut desktop_compositor = FrameCompositor::new(
        framebuffer.size(),
        orbita_video::create_backend(workspace.graphics_backend().label(), framebuffer.info),
    );
    let desktop_renderer = DesktopRenderer::new();
    let mut app_launch = AppLaunchState::new();
    let mut chrome = DesktopChromeState::new();
    let mut pointer = DesktopPointerState::new(
        framebuffer.width().saturating_sub(180),
        framebuffer.height().saturating_sub(160),
    );
    let mut runtime_events = RuntimeEventBuffer::new(24);
    runtime_events.push("boot: orbita runtime initialized");
    runtime_events.push(format!(
        "boot: framebuffer={}x{}",
        summary.framebuffer_width, summary.framebuffer_height
    ));
    runtime_events.push(format!("boot: active app={}", app_launch.active_app().id));
    let mut frame_counter: u32 = 0;

    let mut pending_scope = Some(RedrawScope::Chrome);
    // First DISCOVER and per-lease reporting. Retries run on the stack clock.
    let mut dhcp_started = false;
    let mut dhcp_logged = false;
    let mut dhcp6_started = false;
    let mut dhcp6_logged = false;
    let mut blink_scope: Option<RedrawScope> = None;
    let mut panels = PanelCache {
        total_text: String::new(),
        free_text: String::new(),
        chrome_body: String::new(),
        files_cwd: String::new(),
        files_listing: String::new(),
        files_selected_name: String::new(),
        files_preview_text: String::new(),
        toolchains_combined_text: String::new(),
        network_combined_text: String::new(),
        services_text: String::new(),
        runtime_services_text: String::new(),
        events_text: String::new(),
    };
    panels.refresh(&mut shell_fs, &chrome, &workspace, &shell_env);

    // Графический рабочий стол Orbita (дизайн-система, GPU через virgl).
    // `ui=classic` в /etc/orbita.conf возвращает прежний текстовый цикл.
    let classic = persistent_fs
        .as_ref()
        .map(|(_, _, conf)| conf.lines().any(|l| l.trim() == "ui=classic"))
        .unwrap_or(false);
    if !classic {
        splash.advance(&mut framebuffer, 100);
        #[cfg(feature="test-kit")]
        {
            let machine=test_kit::Machine {
                outputs:firmware_outputs,
                primary:framebuffer.info,
                processors:started_cpus,
                drivers:&bind_report,
                pci:&pci_inventory,
                installed:installed_memory,
                available:summary.usable_memory_bytes,
                battery,
                sectors:persistent_fs.as_ref().map(|(_,drive,_)|drive.sectors()),
            };
            machine.record(&mut shell_fs,live_nic.as_ref());
        }
        let refs = gui::KernelRefs {
            fs: &mut shell_fs,
            env: &mut shell_env,
            procs: &mut process_engine,
            net: &mut net_stack,
            nic: &mut live_nic,
            disk: &mut persistent_fs,
        };
        let output = driver_manager.by_name_any("ac97")
            .and_then(|driver| driver.downcast_mut::<drivers::AudioDriver>())
            .and_then(drivers::AudioDriver::take);
        let serial = driver_manager.by_name_any("virtio-serial")
            .and_then(|driver| driver.downcast_mut::<drivers::SerialDriver>())
            .and_then(drivers::SerialDriver::take);
        let debug_usb = driver_manager.by_name_any("xhci-debug")
            .and_then(|driver| driver.downcast_mut::<drivers::UsbDriver>())
            .and_then(drivers::UsbDriver::take);
        gui::run(
            refs,
            debug_usb,
            output,
            serial,
            battery,
            &pci_inventory,
            firmware_outputs,
            &mut framebuffer,
            timer_plan.quantum_hz as u64,
            started_cpus,
            session_layout,
            ram_capacity,
        );
    }

    loop {
        // Network: drain received frames into the stack and push queued
        // replies (ARP answers, ICMP echoes) out through the selected NIC.
        if let Some(nic) = live_nic.as_mut() {
            let network_now = crate::abi::monotonic_ms();
            net_irq::poll_link(nic, &mut net_stack, network_now);
            net_stack.tcp_tick(network_now);
            dhcp_logged &= net_stack.dhcp_bound;
            dhcp6_logged &= net_stack.dhcp6_bound;
            if !dhcp_started {
                dhcp_started = net_stack.dhcp.is_some() || net_stack.dhcp_start();
                if dhcp_started {
                    println!("Orbita OS: dhcp discover sent (txid=0x{:x})",
                        net_stack.dhcp.as_ref().map(|c| c.transaction_id()).unwrap_or(0));
                }
            }
            if !dhcp6_started {
                dhcp6_started = net_stack.dhcp6.is_some() || net_stack.dhcp6_start();
                if dhcp6_started {
                    println!("Orbita OS: dhcp6 solicit sent (txid=0x{:x})",
                        net_stack.dhcp6.as_ref().map(|c| c.transaction_id()).unwrap_or(0));
                }
            }
            nic.drain_rx_with(|frame| {
                for event in net_stack.receive(frame) {
                    match event {
                        orbita_net::StackEvent::IcmpEchoRequest { source, .. } => {
                            println!("Orbita OS: net icmp echo request from {}", source.text());
                        }
                        orbita_net::StackEvent::ArpResolved { ip, mac } => {
                            println!("Orbita OS: net arp {} -> {}", ip.text(), mac.text());
                        }
                        _ => {}
                    }
                }
            });
            if net_stack.dhcp_bound && !dhcp_logged {
                dhcp_logged = true;
                let iface = net_stack
                    .interfaces
                    .iter()
                    .find(|i| i.kind == orbita_net::InterfaceKind::Ethernet)
                    .map(|i| i.summary())
                    .unwrap_or_default();
                println!("Orbita OS: dhcp bound ok ({iface})");
            }
            if net_stack.dhcp6_bound && !dhcp6_logged {
                dhcp6_logged = true;
                let global = net_stack
                    .ipv6_global()
                    .map(|address| format!("{address}"))
                    .unwrap_or_default();
                println!("Orbita OS: dhcp6 bound ok ({global})");
            }
            net_stack.dispatch_tx(|frames, recycle| nic.send_queued_recycling(frames, recycle));
        }
        net_stack.tcp_tick(crate::abi::monotonic_ms());
        tcp_echo_service(&mut net_stack);

        // Drain the whole PS/2 queue each iteration so typed characters
        // are handled back-to-back instead of one scancode per spin.
        let mut scancode_budget = 32;
        while scancode_budget > 0 {
            let Some(scancode) = poll_ps2_data() else {
                break;
            };
            scancode_budget -= 1;
            if let Some(action) = keyboard.feed(scancode) {
                match handle_console_action(
                    &mut console,
                    &mut shell_fs,
                    &mut process_engine,
                    &mut net_stack,
                    &mut live_nic,
                    persistent_fs.as_mut().map(|(fs, disk, _)| (fs, disk)),
                    &shell_runtime,
                    &mut shell_env,
                    &mut app_launch,
                    &mut chrome,
                    &mut workspace,
                    &mut pointer,
                    framebuffer.width(),
                    framebuffer.height(),
                    &mut runtime_events,
                    action,
                ) {
                    RedrawKind::None => {}
                    RedrawKind::PromptOnly => {
                        // A typed character only changes the prompt line:
                        // repaint the smallest possible region.
                        pending_scope = Some(match pending_scope {
                            Some(RedrawScope::Chrome) => RedrawScope::Chrome,
                            Some(RedrawScope::Full) => RedrawScope::Full,
                            _ => RedrawScope::Prompt,
                        });
                    }
                    RedrawKind::Full => {
                        pending_scope = Some(match pending_scope {
                            Some(RedrawScope::Chrome) => RedrawScope::Chrome,
                            _ => RedrawScope::Full,
                        });
                        // One writer per path. Reapply the live configuration
                        // only after the disk contains the requested bytes.
                        if let Some((diskfs, disk, persisted)) = persistent_fs.as_mut() {
                            let written = sync_ram_to_disk(diskfs, disk, &shell_fs);
                            if written > 0 {
                                println!("Orbita OS: vfs sync wrote {written} file(s) to disk");
                            }
                            if let Ok(bytes) = shell_fs.read_file_path(ORBITA_CONF) {
                                let text = String::from_utf8_lossy(&bytes).into_owned();
                                if text != *persisted
                                    && diskfs.read_file(disk, ORBITA_CONF).as_deref() == Some(bytes.as_slice())
                                {
                                    apply_orbita_conf(&text, &mut console, &mut shell_fs);
                                    *persisted = text;
                                    println!("Orbita OS: /etc/orbita.conf saved to disk, hostname={}", console.hostname);
                                }
                            }
                        }
                    }
                }
            }
        }
        let timer_ticks = TIMER_IRQ_COUNT.load(Ordering::Relaxed);
        let next_cursor_visible = ((timer_ticks / 48) & 1) == 0;
        if console.cursor_visible != next_cursor_visible {
            console.cursor_visible = next_cursor_visible;
            // Blink only repaints the prompt pill — never the whole scene.
            if pending_scope.is_none() {
                blink_scope = Some(RedrawScope::Prompt);
            }
        }
        if let Some(scope) = pending_scope.take().or(blink_scope.take()) {
            if scope != RedrawScope::Prompt {
                // Filesystem-visible state changes only on input, so sync
                // and panel refresh are skipped entirely for blink frames.
                let net_live = live_nic.as_ref().map(|nic| {
                    let stats = nic.stats();
                    (nic.label(), stats.rx_frames, stats.rx_bytes, stats.tx_frames, stats.tx_bytes, net_stack.arp.len())
                });
                let _ = sync_runtime_state(
                    &mut shell_fs,
                    &console,
                    &app_launch,
                    &chrome,
                    &workspace,
                    &pointer,
                    frame_counter,
                    &runtime_events,
                    net_live,
                );
                panels.refresh(&mut shell_fs, &chrome, &workspace, &shell_env);
            }
            draw_desktop_ui(
                &summary,
                &mut framebuffer,
                &mut desktop_compositor,
                &console,
                &panels,
                gpu_identity.as_deref().unwrap_or("UEFI GOP framebuffer"),
                started_cpus,
                frame_counter,
                &mut app_launch,
                &chrome,
                &workspace,
                &pointer,
                &shell_env,
                &desktop_renderer,
                scope,
            );
            frame_counter = frame_counter.wrapping_add(1);
        }
        core::hint::spin_loop();
    }
}

// ---------------------------------------------------------------------------
// Persistent system layout + live configuration.
//
// The disk carries the standard Orbita tree:
//   /bin   system binaries (loaded by the future module loader)
//   /lib   shared libraries
//   /boot  boot-time binaries and the loader config
//   /etc   REAL system configuration: edited inside the OS, applied
//          immediately and persisted to disk
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// VFS bridge: the shell operates on the RAM volume; this bridge makes
// those operations REAL by loading the persistent OrbitaFS into the RAM
// volume at boot and syncing user-writable trees back to disk after
// every shell command.
// ---------------------------------------------------------------------------

fn detect_primary_gpu(pci_inventory: &PciInventory) -> Option<String> {
    pci_inventory.primary_gpu().map(|device| device.summary_line())
}

fn build_pci_inventory_report(
    pci_inventory: &PciInventory,
    gpu_identity: Option<&str>,
) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(format!("Orbita OS: {}", pci_inventory.inventory_summary()));

    match gpu_identity {
        Some(identity) => lines.push(format!(
            "Orbita OS: gpu summary primary={} framebuffer={}",
            identity, "UEFI GOP"
        )),
        None => lines.push(String::from(
            "Orbita OS: gpu summary primary=none framebuffer=UEFI GOP",
        )),
    }

    for gpu in pci_inventory.gpu_devices() {
        lines.push(format!("  gpu candidate {}", gpu.summary_line()));
    }

    for device in pci_inventory.devices() {
        use orbita_hw::XhciPciProbe;
        let detail = match orbita_hw::probe_xhci_pci(device) {
            XhciPciProbe::NotXhci => continue,
            XhciPciProbe::WrongHeader => String::from("non-type0 header"),
            XhciPciProbe::MissingMmio64Bar0 => match device.bars[0] {
                Some(bar) if bar.kind == orbita_hw::PciBarKind::Mmio32 && bar.base >= 0x1000 =>
                    format!("mmio32 BAR0=0x{:x}", bar.base),
                _ => String::from("no assigned MMIO BAR0"),
            },
            XhciPciProbe::Candidate(bar) => format!("mmio64 BAR0=0x{:x}", bar.base),
        };
        lines.push(format!(
            "  pci xhci {} {:04x}:{:04x} {detail} (inventory only)",
            device.address_string(), device.vendor_id.0, device.device_id.0,
        ));
    }

    for line in pci_inventory.device_lines() {
        lines.push(format!("  pci {line}"));
    }

    lines
}

impl ShellOutput for BootConsole {
    fn write_line(&mut self, line: &str) {
        self.push_line(line);
    }

    fn set_status(&mut self, status: &str) {
        self.set_status(status);
    }

    fn clear(&mut self) {
        self.clear();
    }
}

#[alloc_error_handler]
fn alloc_error(layout: Layout) -> ! {
    // Do not allocate a second buffer after the allocator has failed.
    platform::log_line_fmt(format_args!(
        "Orbita OS: allocation failure size={} align={}",
        layout.size(),
        layout.align()
    ));
    platform::halt_forever()
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    platform::log_line_fmt(format_args!("Orbita OS panic: {info}"));
    platform::halt_forever()
}

/// Echo-service listener slot (stage D.3), `usize::MAX` = none.
static ECHO_LISTENER: core::sync::atomic::AtomicUsize =
    core::sync::atomic::AtomicUsize::new(usize::MAX);
/// Active echo connection, `usize::MAX` = idle.
static ECHO_CONN: core::sync::atomic::AtomicUsize =
    core::sync::atomic::AtomicUsize::new(usize::MAX);
/// The bound boot NIC, reachable from socket syscalls.
static LIVE_NIC: AtomicPtr<orbita_hw::network::NetworkDevice> = AtomicPtr::new(core::ptr::null_mut());

/// Transmits queued frames during a syscall. The desktop loop owns the NIC at all
/// other times; this runs only while that loop is blocked in ring-3 execution.
fn transmit_live_batch(stack: &mut orbita_net::NetworkStack) {
    let nic = LIVE_NIC.load(Ordering::Relaxed);
    if nic.is_null() {
        return;
    }
    // SAFETY: single-threaded boot; the NIC lives for the whole run and is
    // not accessed by the desktop loop while the application is running.
    stack.dispatch_tx(|frames, recycle| unsafe { (*nic).send_queued_recycling(frames, recycle) });
}

/// Drains received NIC frames during a syscall so ARP replies and TCP
/// acknowledgements reach the stack while the desktop loop is blocked.
fn poll_live_network(stack: &mut orbita_net::NetworkStack) {
    let nic = LIVE_NIC.load(Ordering::Relaxed);
    if nic.is_null() {
        return;
    }
    // SAFETY: same single-threaded reentrancy argument as transmit_live_batch.
    unsafe {
        net_irq::poll_link(&mut *nic, stack, crate::abi::monotonic_ms());
        (*nic).drain_rx_with(|frame| {
            for _event in stack.receive(frame) {}
        });
    }
}

/// Socket-syscall service round: pump the stack, accept on 9090, echo
/// whatever the peer sent. Runs inside socket syscalls (apps make
/// forward progress without the main loop) and in the main loop.
pub(crate) fn tcp_echo_service(stack: &mut orbita_net::NetworkStack) {
    stack.tcp_pump();
    let listener = ECHO_LISTENER.load(core::sync::atomic::Ordering::Relaxed);
    if listener == usize::MAX {
        return;
    }
    if ECHO_CONN.load(core::sync::atomic::Ordering::Relaxed) == usize::MAX {
        if let Some(conn) = stack.tcp_accept(listener) {
            ECHO_CONN.store(conn, core::sync::atomic::Ordering::Relaxed);
        }
    }
    let conn = ECHO_CONN.load(core::sync::atomic::Ordering::Relaxed);
    if conn != usize::MAX {
        let data = stack.tcp_take_rx(conn);
        if !data.is_empty() {
            stack.tcp_send(conn, &data);
        }
        use orbita_net::tcp_state::TcpState;
        match stack.tcp_state(conn) {
            // Peer closed (half-closed): finish our side and go idle.
            TcpState::CloseWait => {
                stack.tcp_close(conn);
            }
            TcpState::Closed => {
                ECHO_CONN.store(usize::MAX, core::sync::atomic::Ordering::Relaxed);
            }
            _ => {}
        }
    }
}

fn on_timer_irq(_: u8) {
    TIMER_IRQ_COUNT.fetch_add(1, Ordering::Relaxed);
}

fn on_keyboard_irq(_: u8) {
    KEYBOARD_IRQ_COUNT.fetch_add(1, Ordering::Relaxed);
}
