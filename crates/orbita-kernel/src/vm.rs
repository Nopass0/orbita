//! Direct entry and paravirtual I/O for the Orbita VM machine profile.
use alloc::{format, string::String};
use core::{
    ptr::NonNull,
    sync::atomic::{AtomicBool, Ordering},
};
use orbita_arch_x86_64::io::Port;
use orbita_mm::{MemoryRegion, MemoryRegionKind, PhysAddr};
use orbita_proto::{BootInfo, PlatformKind, vm::*};
use orbita_video::{FramebufferInfo, PixelFormat};

static ACTIVE: AtomicBool = AtomicBool::new(false);

pub(crate) fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// Direct boot on the VM v1 memory map. Firmware boots use the ordinary EFI entry.
#[unsafe(no_mangle)]
extern "efiapi" fn orbita_vm_boot_v1(cookie: u64) -> ! {
    if cookie != COOKIE {
        orbita_platform::halt_forever();
    }
    ACTIVE.store(true, Ordering::Relaxed);
    orbita_platform::init_early_console();
    orbita_platform::log_line("Orbita OS: native VM direct entry");
    #[cfg(target_os = "uefi")]
    crate::entropy::initialize_vm();
    let (width, height) = dimensions(input(DISPLAY));
    let info = FramebufferInfo {
        base: FRAME as *mut u8,
        size_bytes: width * height * 4,
        width,
        height,
        stride: width,
        bytes_per_pixel: 4,
        format: PixelFormat::Bgr,
    };
    let mut boot = BootInfo::new(PlatformKind::OrbitaVm, info);
    let usable = 0x0200_0000;
    for (start, end, kind) in [
        (0, usable, MemoryRegionKind::Reserved),
        (usable, HEAP, MemoryRegionKind::Usable),
        (HEAP, RAM_END, MemoryRegionKind::Kernel),
    ] {
        boot.push_memory_region(MemoryRegion {
            start: PhysAddr(start),
            len_bytes: end - start,
            kind,
        });
    }
    boot.push_memory_region(MemoryRegion {
        start: PhysAddr(IMAGE_BASE),
        len_bytes: IMAGE_LIMIT,
        kind: MemoryRegionKind::Kernel,
    });
    let size = (RAM_END - HEAP) as usize;
    unsafe { super::ALLOCATOR.init(NonNull::new(HEAP as *mut u8).unwrap(), size) };
    super::kernel_main(
        boot,
        &crate::boot::FirmwareOutputs::empty(),
        None,
        size / orbita_mm::PAGE_SIZE,
        Some(RAM_END),
        false,
        false,
        &[],
        None,
        #[cfg(all(feature = "xhci-firmware-probe", not(feature = "live-usb")))]
        None,
    )
}

pub(crate) fn input(port: u16) -> u32 {
    unsafe { Port::<u32>::new(port).read() }
}
pub(crate) fn output(port: u16, value: u32) {
    unsafe { Port::<u32>::new(port).write(value) }
}

pub(crate) fn current_size() -> (usize, usize) {
    let profile = input(DISPLAY);
    if profile == DESKTOP
        && let Some(mode) = DesktopMode::decode(input(RESIZE_COMMIT))
    {
        return mode.size();
    }
    dimensions(profile)
}

/// Only the BSP may commit, between frames, with no renderer holding
/// references into the old scanout. Both windows lie in reserved boot RAM.
pub(crate) fn resize(
    mode: DesktopMode,
    info: &mut FramebufferInfo,
    back: &mut alloc::vec::Vec<u32>,
) -> bool {
    if !active() || input(DISPLAY) != DESKTOP || info.base as u64 != FRAME {
        return false;
    }
    let (w, h) = mode.size();
    let len = w * h;
    if back
        .try_reserve_exact(len.saturating_sub(back.len()))
        .is_err()
    {
        return false;
    }
    output(RESIZE_COMMIT, mode.encode());
    if input(RESIZE_COMMIT) != mode.encode() {
        return false;
    }
    back.resize(len, 0);
    info.width = w;
    info.height = h;
    info.stride = w;
    info.size_bytes = len * 4;
    true
}

pub(crate) fn transfer(lba: u32, buffer: &mut [u8; 512], write: bool) -> bool {
    // Port I/O uses nomem. Fence the mailbox copies on both sides of the doorbell.
    let mailbox = BOUNCE as *mut u8;
    if write {
        unsafe { core::ptr::copy_nonoverlapping(buffer.as_ptr(), mailbox, 512) }
    }
    core::sync::atomic::compiler_fence(Ordering::SeqCst);
    output(if write { WRITE } else { READ }, lba);
    if input(STATUS) != 1 {
        return false;
    }
    core::sync::atomic::compiler_fence(Ordering::SeqCst);
    if !write {
        unsafe { core::ptr::copy_nonoverlapping(mailbox, buffer.as_mut_ptr(), 512) }
    }
    true
}

pub(crate) fn cpu_report() -> String {
    let leaf = core::arch::x86_64::__cpuid(0);
    let mut vendor = [0; 12];
    for (dst, word) in vendor
        .chunks_exact_mut(4)
        .zip([leaf.ebx, leaf.edx, leaf.ecx])
    {
        dst.copy_from_slice(&word.to_le_bytes());
    }
    let signature = core::arch::x86_64::__cpuid(1).eax;
    let backend = match input(PROCESSOR) {
        CPU_KVM => "kvm",
        CPU_WHP => "whp",
        _ => "software-x86_64",
    };
    format!(
        "guest CPUID vendor={} signature={signature:#010x} vcpus=1 backend={backend}",
        core::str::from_utf8(&vendor).unwrap_or("unknown")
    )
}

pub(crate) fn adapter() -> &'static str {
    // VM writes the terminated UTF-8 name before acknowledging the first present.
    let bytes = unsafe { core::slice::from_raw_parts(ADAPTER_NAME as *const u8, 256) };
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(256);
    core::str::from_utf8(&bytes[..end]).unwrap_or("unknown")
}

/// Submit a real triangle and compare two GPU readback pixels inside the guest.
pub(crate) fn triangle_test() -> Result<String, String> {
    if !active() {
        return Err(String::from("vmgpu: requires Orbita VM"));
    }
    let mut vertices = [0u8; 36];
    for (vertex, (x, y)) in
        vertices
            .chunks_exact_mut(12)
            .zip([(-0.5f32, -0.5f32), (0.5, -0.5), (0., 0.5)])
    {
        vertex[..4].copy_from_slice(&x.to_le_bytes());
        vertex[4..8].copy_from_slice(&y.to_le_bytes());
        vertex[8..].copy_from_slice(&[8, 90, 143, 255]);
    }
    // The synchronous doorbell owns the mailbox until the queue completes.
    unsafe {
        core::ptr::copy_nonoverlapping(vertices.as_ptr(), VERTICES as *mut u8, vertices.len())
    };
    core::sync::atomic::compiler_fence(Ordering::SeqCst);
    output(TRIANGLE, 1);
    core::sync::atomic::compiler_fence(Ordering::SeqCst);
    let (width, height) = current_size();
    let result = result_frame(width, height) as *const u32;
    let center = unsafe { result.add(height / 2 * width + width / 2).read_volatile() };
    let corner = unsafe { result.read_volatile() };
    if center != 0xff085a8f || corner != unsafe { (FRAME as *const u32).read_volatile() } {
        return Err(format!(
            "vmgpu: readback mismatch, center={center:#010x} corner={corner:#010x}"
        ));
    }
    Ok(format!(
        "Vulkan triangle verified in guest: center={center:#010x}, corner unchanged, adapter={}",
        adapter()
    ))
}
