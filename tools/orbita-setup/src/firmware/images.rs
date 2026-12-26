//! Only the image for the requested operation is read. No search on other
//! drives, environment fallback, write access, or unverified chainloading.
use super::*;
use orbita_setup::payload::{Manifest, Role};
use uefi::proto::media::file::{File, FileAttribute, FileInfo, FileMode};

#[used]
#[unsafe(link_section = ".orbita")]
pub(super) static IMAGES: Manifest =
    Manifest(*include_bytes!(concat!(env!("OUT_DIR"), "/manifest.bin")));

pub(super) fn read(role: Role, mut progress: impl FnMut(u16)) -> Result<Vec<u8>> {
    let expected = IMAGES.length(role)?;
    let name = match role {
        Role::Demo => uefi::cstr16!("DEMO.EFI"),
        Role::System => uefi::cstr16!("SYSTEM.EFI"),
    };
    let mut fs = boot::get_image_file_system(boot::image_handle()).map_err(|_| Error::Read)?;
    let mut root = fs.open_volume().map_err(|_| Error::Read)?;
    let mut file = root
        .open(name, FileMode::Read, FileAttribute::empty())
        .map_err(|_| Error::Read)?
        .into_regular_file()
        .ok_or(Error::Payload)?;
    if file
        .get_boxed_info::<FileInfo>()
        .map_err(|_| Error::Read)?
        .file_size()
        != expected as u64
    {
        return Err(Error::Payload);
    }
    let mut data = bytes(expected)?;
    let mut rest = data.as_mut_slice();
    while !rest.is_empty() {
        let size = rest.len().min(1024 * 1024);
        let n = file.read(&mut rest[..size]).map_err(|_| Error::Read)?;
        if n == 0 || n > rest.len() {
            return Err(Error::Read);
        }
        rest = &mut rest[n..];
        progress(((expected - rest.len()) * 1000 / expected) as u16);
    }
    Ok(data)
}

pub(super) fn demo(progress: impl FnMut(u16)) -> Result<Handle> {
    let data = read(Role::Demo, progress)?;
    let image = IMAGES.check(Role::Demo, &data)?;
    boot::load_image(
        boot::image_handle(),
        boot::LoadImageSource::FromBuffer {
            buffer: image.bytes(),
            file_path: None,
        },
    )
    .map_err(|_| Error::Payload)
}
