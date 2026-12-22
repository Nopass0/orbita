//! Early boot: UEFI GOP mode selection, framebuffer handoff, and memory-map ingestion.


extern crate alloc;

use orbita_mm::{MemoryRegion, MemoryRegionKind, PAGE_SIZE, PhysAddr};
use orbita_platform as platform;
use orbita_std::println;
use orbita_video::{FramebufferInfo, PixelFormat};
use uefi::boot::{self, ScopedProtocol};
use uefi::mem::memory_map::MemoryType as UefiMemoryType;
use uefi::prelude::*;
use uefi::proto::console::gop::{GraphicsOutput, Mode, PixelFormat as UefiPixelFormat};

pub(crate) fn open_graphics_output() -> Result<ScopedProtocol<GraphicsOutput>, Status> {
    let handle = boot::get_handle_for_protocol::<GraphicsOutput>().map_err(|err| err.status())?;
    boot::open_protocol_exclusive::<GraphicsOutput>(handle).map_err(|err| err.status())
}

/// Total installed system RAM, if the firmware provides a complete
/// inventory. Read it before ExitBootServices. Only the resulting count
/// survives, never a pointer to a reclaimable configuration table.
pub(crate) fn installed_memory() -> Option<u64> {
    use orbita_hw::smbios::{installed_bytes, table_bounds};
    use uefi::mem::memory_map::MemoryMap;
    use uefi::table::cfg::ConfigTableEntry;

    let map = boot::memory_map(UefiMemoryType::LOADER_DATA).ok()?;
    let read = |address: u64, len: usize| {
        let end = address.checked_add(len as u64)?;
        if address == 0 || end > 1 << 47 || !map.entries().any(|d|
            matches!(d.ty, UefiMemoryType::ACPI_RECLAIM | UefiMemoryType::ACPI_NON_VOLATILE
                | UefiMemoryType::BOOT_SERVICES_DATA | UefiMemoryType::RUNTIME_SERVICES_DATA)
                && address >= d.phys_start
                && end - d.phys_start <= d.page_count.saturating_mul(4096)) {
            return None;
        }
        // SAFETY: UEFI supplies these immutable tables in its identity
        // map. The extent fits a single firmware RAM descriptor above.
        Some(unsafe { core::slice::from_raw_parts(address as *const u8, len) })
    };
    uefi::system::with_config_table(|tables| {
        for (guid, length) in [
            (ConfigTableEntry::SMBIOS3_GUID, 24),
            (ConfigTableEntry::SMBIOS_GUID, 31),
        ] {
            for entry in tables.iter().filter(|e| e.guid == guid) {
                if let Some((address, length)) = read(entry.address as u64, length).and_then(table_bounds)
                    && let Some(bytes) = read(address, length).and_then(installed_bytes)
                {
                    return Some(bytes);
                }
            }
        }
        None
    })
}

/// Enabled, healthy xAPIC destinations from firmware, excluding the BSP.
/// Kept inline because the kernel heap is not available during enumeration.
pub(crate) fn application_processors() -> ([u8; 7], usize) {
    use uefi::proto::pi::mp::MpServices;
    let mut ids = [0; 7];
    let mut used = 0;
    if let Ok(mp) = boot::get_handle_for_protocol::<MpServices>()
        .and_then(boot::open_protocol_exclusive::<MpServices>)
        && let Ok(count) = mp.get_number_of_processors()
    {
        for index in 0..count.total {
            let Ok(cpu) = mp.get_processor_info(index) else { continue };
            let Ok(id) = u8::try_from(cpu.processor_id) else { continue };
            if !cpu.is_bsp() && cpu.is_enabled() && cpu.is_healthy()
                && id != 255 && !ids[..used].contains(&id)
            {
                ids[used] = id;
                used += 1;
                if used == ids.len() { break; }
            }
        }
    }
    (ids, used)
}

pub(crate) fn select_best_mode(gop: &mut GraphicsOutput) {
    log_gop_modes(gop);

    let current = gop.current_mode_info().resolution();
    let current_aspect = aspect_ratio(current.0, current.1);

    let best_mode = gop
        .modes()
        .filter(|mode| is_direct_framebuffer_mode(mode))
        .max_by_key(|mode| mode_score(mode, current_aspect));

    if let Some(mode) = best_mode {
        let (width, height) = mode.info().resolution();
        println!(
            "Orbita OS: selected GOP mode {}x{}",
            width, height
        );
        let _ = gop.set_mode(&mode);
    }
}

pub(crate) fn log_gop_modes(gop: &GraphicsOutput) {
    platform::log_line("Orbita OS: available GOP modes:");
    for mode in gop.modes() {
        let (width, height) = mode.info().resolution();
        let format = match mode.info().pixel_format() {
            UefiPixelFormat::Rgb => "rgb",
            UefiPixelFormat::Bgr => "bgr",
            UefiPixelFormat::Bitmask => "bitmask",
            UefiPixelFormat::BltOnly => "blt-only",
        };
        println!(
            "  {}x{} stride={} format={}",
            width,
            height,
            mode.info().stride(),
            format
        );
    }
}

pub(crate) fn is_direct_framebuffer_mode(mode: &Mode) -> bool {
    matches!(mode.info().pixel_format(), UefiPixelFormat::Rgb | UefiPixelFormat::Bgr)
}

pub(crate) fn mode_score(mode: &Mode, current_aspect: (usize, usize)) -> (u8, u8, u8, usize, usize) {
    let (width, height) = mode.info().resolution();
    let aspect = aspect_ratio(width, height);
    let full_hd = if width == 1920 && height == 1080 { 1 } else { 0 };
    let widescreen_16_9 = if aspect == (16, 9) { 1 } else { 0 };
    let aspect_match = if aspect == current_aspect { 1 } else { 0 };
    let non_square_area = if width != height { area_or_zero(width, height) } else { 0 };
    (full_hd, widescreen_16_9, aspect_match, non_square_area, width)
}

pub(crate) fn area_or_zero(width: usize, height: usize) -> usize {
    width.saturating_mul(height)
}

pub(crate) fn aspect_ratio(width: usize, height: usize) -> (usize, usize) {
    let gcd = gcd(width.max(1), height.max(1));
    (width / gcd, height / gcd)
}

pub(crate) fn gcd(mut a: usize, mut b: usize) -> usize {
    while b != 0 {
        let rem = a % b;
        a = b;
        b = rem;
    }
    a.max(1)
}

pub(crate) fn framebuffer_from_gop(gop: &mut GraphicsOutput) -> Result<FramebufferInfo, Status> {
    let info = gop.current_mode_info();
    let format = match info.pixel_format() {
        UefiPixelFormat::Rgb => PixelFormat::Rgb,
        UefiPixelFormat::Bgr => PixelFormat::Bgr,
        _ => return Err(Status::UNSUPPORTED),
    };

    let mut buffer = gop.frame_buffer();
    let (width, height) = info.resolution();

    Ok(FramebufferInfo {
        base: buffer.as_mut_ptr(),
        size_bytes: buffer.size(),
        width,
        height,
        stride: info.stride(),
        bytes_per_pixel: 4,
        format,
    })
}

pub(crate) fn map_memory_region(descriptor: &uefi::mem::memory_map::MemoryDescriptor) -> MemoryRegion {
    let kind = match descriptor.ty {
        UefiMemoryType::CONVENTIONAL => MemoryRegionKind::Usable,
        UefiMemoryType::LOADER_CODE | UefiMemoryType::LOADER_DATA => MemoryRegionKind::Kernel,
        UefiMemoryType::BOOT_SERVICES_CODE | UefiMemoryType::BOOT_SERVICES_DATA => MemoryRegionKind::Usable,
        UefiMemoryType::ACPI_NON_VOLATILE | UefiMemoryType::ACPI_RECLAIM => MemoryRegionKind::Acpi,
        UefiMemoryType::MMIO | UefiMemoryType::MMIO_PORT_SPACE => MemoryRegionKind::Mmio,
        _ => MemoryRegionKind::Reserved,
    };

    MemoryRegion {
        start: PhysAddr(descriptor.phys_start),
        len_bytes: descriptor.page_count.saturating_mul(PAGE_SIZE as u64),
        kind,
    }
}

pub(crate) fn halt_with_status(status: Status) -> ! {
    platform::log_line_fmt(format_args!("Orbita OS halted with status {status:?}"));
    platform::halt_forever()
}
