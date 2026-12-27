//! Firmware-independent package transport. Writable user state is isolated.

#[cfg(feature = "live-usb")]
pub(crate) mod session;
#[cfg(feature = "live-telegram")]
pub(crate) mod desktop;

use orbita_fs::diskfs::SectorDevice;

const IMAGE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/live-packages.img"));
const COMPRESSED: bool = env!("ORBITA_EMBEDDED_COMPRESSED").as_bytes()[0] == b'1';
const SECTOR_SIZE: usize = 512;

/// A sector view over the package volume embedded at build time.
/// No implementation path writes to the image or performs device I/O.
pub(crate) struct EmbeddedPackages {
    packed: Option<orbita_zip::volume::Volume<'static>>,
}

impl EmbeddedPackages {
    pub(crate) fn new() -> Self {
        Self {
            packed: if COMPRESSED {
                orbita_zip::volume::Volume::open(IMAGE)
            } else {
                None
            },
        }
    }
}

impl SectorDevice for EmbeddedPackages {
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR_SIZE]) -> bool {
        if COMPRESSED {
            let Some(sector) = self.packed.as_mut().and_then(|v| v.sector(lba)) else {
                return false;
            };
            out.copy_from_slice(sector);
            return true;
        }
        if IMAGE.len() > 16 << 20 || IMAGE.get(510..512) != Some(&[0x55, 0xaa]) {
            return false;
        }
        let Some(start) = (lba as usize).checked_mul(SECTOR_SIZE) else {
            return false;
        };
        let Some(end) = start.checked_add(SECTOR_SIZE) else {
            return false;
        };
        let Some(src) = IMAGE.get(start..end) else {
            return false;
        };
        out.copy_from_slice(src);
        true
    }

    fn write_sector(&mut self, _lba: u32, _data: &[u8; SECTOR_SIZE]) -> bool {
        false
    }
}
