//! Capture the actual UEFI boot ESP on the BSP before ExitBootServices.
//! The kernel can bind only that controller and that port. The disk layer
//! separately requires two matching GPTs and a valid provisioned filesystem.
use orbita_fs::provision::{ESP_MIB, MIB, Origin};
use spin::Mutex;
use uefi::{
    boot::{self, OpenProtocolAttributes as Attr, OpenProtocolParams},
    proto::{
        device_path::DevicePath,
        loaded_image::LoadedImage,
        media::{
            block::BlockIO,
            file::{File, FileAttribute, FileMode},
            fs::SimpleFileSystem,
        },
    },
};

static SOURCE: Mutex<Option<(Origin, bool)>> = Mutex::new(None);

pub(crate) fn identify() -> Result<(), &'static str> {
    let agent = boot::image_handle();
    let image = boot::open_protocol_exclusive::<LoadedImage>(agent).map_err(|_| "loaded image")?;
    let handle = image.device().ok_or("no EFI device")?;
    let params = || OpenProtocolParams {
        handle,
        agent,
        controller: None,
    };
    // SAFETY: only the BSP uses the handles, synchronously. GetProtocol
    // does not detach the firmware's filesystem driver.
    let path = unsafe { boot::open_protocol::<DevicePath>(params(), Attr::GetProtocol) }
        .map_err(|_| "device path")?;
    let source = Origin::parse(path.as_bytes()).ok_or("not the installed SATA ESP")?;
    // SAFETY: read-only metadata on the device which loaded this image.
    let io = unsafe { boot::open_protocol::<BlockIO>(params(), Attr::GetProtocol) }
        .map_err(|_| "partition IO")?;
    let m = io.media();
    if !m.is_logical_partition()
        || !m.is_media_present()
        || m.is_read_only()
        || m.is_removable_media()
        || m.block_size() != 512
        || m.last_block() != u64::from(ESP_MIB * MIB) - 1
    {
        return Err("unexpected boot volume");
    }
    // SAFETY: the firmware services are active and no other call is in flight.
    let mut fs = unsafe { boot::open_protocol::<SimpleFileSystem>(params(), Attr::GetProtocol) }
        .map_err(|_| "ESP filesystem")?;
    let mut root = fs.open_volume().map_err(|_| "ESP unavailable")?;
    let mut marker = root
        .open(
            uefi::cstr16!("ORBITA.NET"),
            FileMode::Read,
            FileAttribute::empty(),
        )
        .map_err(|_| "installed network profile missing")?
        .into_regular_file()
        .ok_or("network profile")?;
    let mut bytes = [0u8; 2];
    let net = marker.read(&mut bytes).ok() == Some(1) && bytes[0] == b'1';
    *SOURCE.lock() = Some((source, net));
    orbita_platform::log_line_fmt(format_args!(
        "Orbita OS: installed SATA boot controller=00:{:02x}.{} port={} ethernet={net}",
        source.sata.device, source.sata.function, source.sata.port
    ));
    Ok(())
}

pub(crate) fn origin() -> Option<Origin> {
    SOURCE.lock().map(|(source, _)| source)
}
pub(crate) fn ethernet() -> bool {
    SOURCE.lock().is_some_and(|(_, enabled)| enabled)
}
