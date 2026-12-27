//! Optional read-only application on the same FAT volume as BOOTX64.EFI.
//! Only a kernel-owned allocation crosses ExitBootServices. No controller
//! enumeration, separate data partition or writes are required.
use alloc::{sync::Arc, vec::Vec};
use orbita_fs::MemoryVolume;
use orbita_linux_abi::profile::{PACKAGE, Telegram};
use orbita_std::println;
use spin::Mutex;
use uefi::{
    Handle, boot,
    proto::media::file::{File, FileAttribute, FileMode},
};

type Volume = Arc<Vec<u8>>;
static BOOT_VOLUME: Mutex<Option<Volume>> = Mutex::new(None);

fn open(image: Handle) -> Result<Volume, &'static str> {
    let mut device = boot::get_image_file_system(image).map_err(|_| "boot filesystem")?;
    let mut root = device.open_volume().map_err(|_| "boot directory")?;
    let mut file = root
        .open(
            uefi::cstr16!("TELEGRAM.ORB"),
            FileMode::Read,
            FileAttribute::empty(),
        )
        .map_err(|_| "missing TELEGRAM.ORB")?
        .into_regular_file()
        .ok_or("not a file")?;
    Telegram::read_boot_volume(|buffer| file.read(buffer).map_err(|_| "boot file read"))
}

/// Read only during BSP boot. Insufficient memory, invalid media and a
/// missing file must all keep the remainder of the Live desktop usable.
pub(crate) fn read(image: Handle, heap_bytes: usize) {
    if heap_bytes < 640 << 20 {
        println!("usb: Telegram skipped (requires a 640 MiB heap)");
        return;
    }
    println!("usb: reading TELEGRAM.ORB from boot volume");
    match open(image) {
        Ok(data) => {
            println!("usb: Telegram boot file pinned bytes={}", data.len());
            *BOOT_VOLUME.lock() = Some(data);
        }
        Err(reason) => println!("usb: Telegram unavailable ({reason})"),
    }
}

/// Keep the same immutable bytes used by the normal desktop registry. Do
/// not replace any profile provided by the embedded package disk.
pub(crate) fn stage(fs: &mut MemoryVolume) {
    let Some(data) = BOOT_VOLUME.lock().take() else {
        return;
    };
    if fs.metadata_literal_file(PACKAGE).is_ok() || fs.install_version(PACKAGE, data).is_err() {
        println!("usb: Telegram package skipped");
    } else {
        println!("usb: Telegram staged from boot volume");
    }
}
