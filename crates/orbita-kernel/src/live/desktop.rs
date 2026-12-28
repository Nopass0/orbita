//! Only the firmware-selected USB partition is eligible. Opening the
//! transport does not mount FAT, read application bytes or allocate an image.
//! All file operations use Orbita's xHCI driver after ExitBootServices.
use super::session::source;
use orbita_std::println;

/// Optional launch source. The rest of the desktop must stay usable if
/// xHCI, the exact boot device or sufficient heap is unavailable.
pub(crate) fn register(heap_bytes: usize, enabled: bool) {
    if heap_bytes < 640 << 20 {
        println!("usb: Telegram skipped (requires a 640 MiB heap)");
        return;
    }
    if !enabled {
        println!("usb: Telegram unavailable (native services)");
        return;
    }
    match source::open() {
        Ok(disk) => {
            crate::abi::linux_window::register(
                crate::boot::packages::Packages::from_usb(disk),
                "/TELEGRAM.ORB",
                source::busy,
            );
            println!("usb: Telegram boot partition registered for on-demand reads");
        }
        Err(reason) => println!("usb: Telegram unavailable ({reason})"),
    }
}
