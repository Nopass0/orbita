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

/// Consult only the boot image's filesystem while boot services are active.
/// One extra byte distinguishes a full valid record from a truncated prefix.
#[cfg(not(any(feature = "phone", feature = "server")))]
fn requested_mode() -> Option<(usize, usize)> {
    use orbita_video::boot_mode;
    use uefi::proto::media::file::{File, FileAttribute, FileMode};

    let mut fs = boot::get_image_file_system(boot::image_handle()).ok()?;
    let mut root = fs.open_volume().ok()?;
    let mut file = root
        .open(cstr16!("orbita-mode.txt"), FileMode::Read, FileAttribute::empty())
        .ok()?
        .into_regular_file()?;
    let mut record = [0; boot_mode::MAX_BYTES + 1];
    let mut used = 0;
    while used < record.len() {
        let count = file.read(&mut record[used..]).ok()?;
        if count == 0 {
            break;
        }
        used += count;
    }
    boot_mode::parse(&record[..used])
}

pub(crate) fn select_best_mode(gop: &mut GraphicsOutput) {
    log_gop_modes(gop);

    let current = gop.current_mode_info().resolution();
    let current_aspect = aspect_ratio(current.0, current.1);

    #[cfg(not(any(feature = "phone", feature = "server")))]
    if let Some((width, height)) = requested_mode() {
        let requested = gop.modes().find(|mode| {
            is_direct_framebuffer_mode(mode) && mode.info().resolution() == (width, height)
        });
        if let Some(mode) = requested
            && gop.set_mode(&mode).is_ok()
            && gop.current_mode_info().resolution() == (width, height)
        {
            println!("Orbita OS: selected GOP mode {}x{} (orbita-mode.txt)", width, height);
            return;
        }
        println!("Orbita OS: requested GOP mode {}x{} unavailable, using auto", width, height);
    }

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

/// Optional, read-only main battery sample. The compatible v1 and v2
/// EFI_BATTERY_CHARGING_PROTOCOL interfaces have the same leading function.
/// No protocol pointer or firmware callback survives ExitBootServices.
pub(crate) fn battery() -> Option<orbita_mobile::Battery> {
    use uefi::proto::unsafe_protocol;
    #[repr(C)]
    #[unsafe_protocol("840cb643-8198-428a-a8b3-a072ce57cdb9")]
    struct BatteryProtocol {
        status:
            Option<unsafe extern "efiapi" fn(*mut BatteryProtocol, *mut u32, *mut u32, *mut i32) -> Status>,
    }

    let handle = boot::get_handle_for_protocol::<BatteryProtocol>().ok()?;
    // GetProtocol does not force an installed charging driver to disconnect.
    // SAFETY: the call is synchronous and read-only. Boot services are still
    // active, the interface is not installed, uninstalled or retained by us.
    let mut protocol = unsafe {
        boot::open_protocol::<BatteryProtocol>(
            boot::OpenProtocolParams {
                handle,
                agent: boot::image_handle(),
                controller: None,
            },
            boot::OpenProtocolAttributes::GetProtocol,
        )
    }
    .ok()?;
    let mut level = u32::MAX;
    let mut rated = u32::MAX;
    let mut current = i32::MIN;
    let read = protocol.status?;
    // SAFETY: protocol pointer is live, output parameters have firmware ABI
    // widths and point to separate writable stack slots for the whole call.
    let result = unsafe { read(&mut *protocol, &mut level, &mut rated, &mut current) };
    if result != Status::SUCCESS {
        return None;
    }
    orbita_mobile::Battery::from_firmware(level, rated, current)
}
