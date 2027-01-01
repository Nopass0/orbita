//! A system-only mount for linked desktop mains. Authenticate the whole
//! bounded volume before parsing the first archive entry. No file supplied
//! by a desktop application contributes to this mount.
use super::{Content, Store};
use crate::{
    image::{command::{INTERPRETER, delivery_name, plan::Code}, validate_library},
    prelude::*,
};
use alloc::sync::Arc;
use sha2::{Digest, Sha256};
#[cfg(feature = "source-desktop-extra")]
use orbita_compat::native::image::source::{DesktopSupplement, DiskImage, EXTRA_BYTES};

#[cfg(feature = "source-desktop-disk")]
pub(crate) mod file;
#[cfg(feature = "source-desktop-volume")]
pub(crate) mod volume;
#[cfg(feature = "source-desktop-index")]
pub(crate) mod index;

const PIN: (usize, [u8; 32]) = pin(include_bytes!("../../profiles/source-desktop.lock"));
/// Exact byte length of the system tar, including its zero padding.
pub const VOLUME_BYTES: usize = PIN.0;
/// Independent digest of the complete system-only tar.
pub const VOLUME_SHA256: [u8; 32] = PIN.1;

const BAD: &str = "run: desktop system volume unavailable";
const LIB: &str = "/usr/lib/x86_64-linux-gnu/";
const LOADER: &str = "/usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2";
const FONTS: &[u8] = include_bytes!("../../profiles/fonts.conf");
const REQUIRED: &[&str] = &[
    "libc.so.6", "libdl.so.2", "libm.so.6", "libpthread.so.0", "libpangocairo-1.0.so.0",
    "libcairo.so.2", "libgio-2.0.so.0", "libpangoft2-1.0.so.0", "libpango-1.0.so.0",
    "libgobject-2.0.so.0", "libglib-2.0.so.0", "libfreetype.so.6", "libfontconfig.so.1",
    "librt.so.1",
];

// Share a single textual pin with the offline builder. Neither the byte
// count nor the digest is read from the boot volume.
const fn pin(text: &[u8]) -> (usize, [u8; 32]) {
    let mut size = 0;
    let mut i = 0;
    while i < 8 && text[i].is_ascii_digit() {
        size = size * 10 + (text[i] - b'0') as usize;
        i += 1;
    }
    assert!(text[0] != b'0' && text[i] == b' ' && size > 0 && size <= 64 << 20 && size % 512 == 0);
    i += 1;
    let mut digest = [0u8; 32];
    let mut n = 0;
    while n < 64 {
        let value = match text[i + n] {
            c @ b'0'..=b'9' => c - b'0',
            c @ b'a'..=b'f' => c - b'a' + 10,
            _ => panic!("invalid desktop system digest"),
        };
        digest[n / 2] = (digest[n / 2] << 4) | value;
        n += 1;
    }
    i += 64;
    if text[i] == b'\r' {
        i += 1;
    }
    assert!(text[i] == b'\n' && i + 1 == text.len());
    (size, digest)
}

/// An authenticated system volume. Only this immutable allocation can
/// cross the job queue. The BSP creates all Rc-backed state on launch.
#[derive(Clone)]
pub struct DesktopSystem {
    volume: Arc<Vec<u8>>,
    #[cfg(feature = "source-desktop-volume")]
    reused_transfer: bool,
    // For indexed reads volume is the authenticated index allocation.
    #[cfg(feature = "source-desktop-index")]
    archive: Option<Arc<dyn orbita_fs::FileSource>>,
    #[cfg(feature = "source-desktop-extra")]
    supplement: Option<DesktopSupplement>,
    #[cfg(feature = "source-origin")]
    pub(crate) origin: Option<Arc<dyn orbita_fs::FileSource>>,
    #[cfg(feature = "source-origin-addon")]
    pub(crate) addon: Option<Arc<dyn orbita_fs::FileSource>>,
}

impl DesktopSystem {
    /// Authenticate the complete volume before queueing the application.
    pub fn new(volume: Arc<Vec<u8>>) -> Result<Self, &'static str> {
        if volume.len() != VOLUME_BYTES {
            return Err(BAD);
        }
        #[cfg(feature = "source-desktop-volume")]
        let reused_transfer = volume::verified(&volume);
        #[cfg(not(feature = "source-desktop-volume"))]
        let reused_transfer = false;
        if !reused_transfer && Sha256::digest(volume.as_slice())[..] != VOLUME_SHA256 {
            return Err(BAD);
        }
        Ok(Self {
            volume,
            #[cfg(feature = "source-desktop-volume")]
            reused_transfer,
            #[cfg(feature = "source-desktop-index")]
            archive: None,
            #[cfg(feature = "source-desktop-extra")]
            supplement: None,
            #[cfg(feature = "source-origin")]
            origin: None,
            #[cfg(feature = "source-origin-addon")]
            addon: None,
        })
    }

    /// A sealed supplement travels with its original checked source.
    /// Never combine it with a resident system or an aliased archive.
    #[cfg(feature = "source-desktop-extra")]
    pub(crate) fn for_disk(mut self, image: &DiskImage) -> Result<Self, &'static str> {
        if self.supplement.is_some() {
            return Err(BAD);
        }
        if let Some(extra) = image.supplement() {
            let base = self.archive.as_ref().ok_or(BAD)?;
            if Arc::ptr_eq(base, extra.archive()) || Arc::ptr_eq(&self.volume, extra.index()) {
                return Err(BAD);
            }
            self.supplement = Some(extra.clone());
        }
        Ok(self)
    }

    #[cfg(feature = "source-desktop-extra")]
    pub(crate) fn supplement(&self) -> Option<&DesktopSupplement> {
        self.supplement.as_ref()
    }

    /// Immutable admission bytes. An indexed system retains the index here
    /// and the original tar handle separately. Reauthorize both at dispatch.
    pub fn version(&self) -> &Arc<Vec<u8>> {
        &self.volume
    }

    /// Count the mounted tar once, independent of links or private edits.
    pub fn bytes(&self) -> usize {
        #[cfg(feature = "source-desktop-extra")]
        if self.supplement.is_some() {
            return VOLUME_BYTES + EXTRA_BYTES;
        }
        VOLUME_BYTES
    }

    #[cfg(feature = "source-desktop-index")]
    pub(crate) fn archive(&self) -> Option<&Arc<dyn orbita_fs::FileSource>> {
        self.archive.as_ref()
    }

    /// Resolve the separately checked system components on the BSP.
    pub(crate) fn into_store(self) -> Result<Store, &'static str> {
        #[cfg(feature = "source-desktop-index")]
        if let Some(archive) = self.archive {
            return index::mount(
                self.volume, archive,
                #[cfg(feature = "source-desktop-extra")]
                self.supplement,
            );
        }
        let mut store = Store::new();
        let initial = store.files.len();
        store.snapshot(self.volume, 0).map_err(|_| BAD)?;
        prepare(&mut store, initial)?;
        Ok(store)
    }

    /// Expose the same reader-approved source bytes through /proc/self/exe.
    /// Only the interpreter is a command image. A file mode or an alias
    /// cannot grant the main a second, unchecked entry through exec.
    pub(crate) fn mount(self, path: &str, main: Arc<Vec<u8>>) -> Result<Store, &'static str> {
        use orbita_compat::native::image::source::MAX_DESKTOP_FILE;

        let len = main.len();
        if !path.strip_prefix("/usr/bin/").is_some_and(delivery_name)
            || !(1 << 20..=MAX_DESKTOP_FILE).contains(&len)
        {
            return Err(BAD);
        }
        let mut store = self.into_store()?;
        if store.dirs.contains(path) || store.files.contains_key(path) || store.links.contains_key(path) {
            return Err(BAD);
        }
        store.install(path, Content::window(main, 0..len));
        store.modes.insert(path.into(), 0o555);
        Ok(store)
    }
}

fn library(name: &str) -> bool {
    name.starts_with(LIB) && name.rsplit('/').next().is_some_and(|leaf| {
        leaf.split_once(".so").is_some_and(|(base, suffix)| {
            !base.is_empty() && (suffix.is_empty() || suffix.starts_with('.'))
        })
    })
}

fn data_file(name: &str) -> bool {
    name.starts_with("/usr/share/X11/xkb/")
        || name.starts_with("/usr/lib/locale/C.utf8/LC_")
        || matches!(name.strip_prefix(LIB), Some(
            "gconv/gconv-modules" | "gconv/gconv-modules.cache" | "gconv/gconv-modules.d/gconv-modules-extra.conf"
        ))
        || matches!(name.strip_prefix("/usr/share/fonts/truetype/dejavu/"), Some(
            "DejaVuSans.ttf" | "DejaVuSans-Bold.ttf" | "DejaVuSerif.ttf" | "DejaVuSerif-Bold.ttf"
        ))
}

fn prepare(store: &mut Store, initial: usize) -> Result<(), &'static str> {
    // The authenticated output of build-source-desktop.py contains
    // 369 shared objects, one loader, 310 data files and 76 aliases.
    if store.files.len() != initial + 680 || store.links.len() != 76
        || !store.hardlinks.is_empty() || !store.command_images.is_empty()
    {
        return Err(BAD);
    }
    let (mut modules, mut data) = (0, 0);
    for (path, bytes) in &store.files {
        if path == LOADER || !path.starts_with("/usr/") {
            continue;
        }
        let mode = if library(path) {
            validate_library(bytes)?;
            modules += 1;
            0o555
        } else if data_file(path)
            && !bytes.starts_with(b"ORBIMG") && !bytes.starts_with(b"\x7fELF")
            && !bytes.starts_with(b"#!") && !bytes.starts_with(b"MZ")
        {
            data += 1;
            0o444
        } else {
            return Err(BAD);
        };
        store.modes.insert(path.clone(), mode);
    }
    if (modules, data) != (369, 310) {
        return Err(BAD);
    }
    for link in store.links.keys() {
        if !(library(link) || data_file(link) || link == "/usr/lib64/ld-linux-x86-64.so.2")
            || store.file(link).is_err()
        {
            return Err(BAD);
        }
    }
    store.links.insert("/lib64".into(), "/usr/lib64".into());
    store.links.insert("/lib".into(), "/usr/lib".into());
    if store.resolve(INTERPRETER).map_err(|_| BAD)? != LOADER {
        return Err(BAD);
    }
    for name in REQUIRED {
        let bytes = store.file(&[LIB, name].concat()).map_err(|_| BAD)?;
        if !bytes.starts_with(b"ORBIMG\x04\x01") {
            return Err(BAD);
        }
    }

    // Only the command linker needs a standalone Code owner. All other
    // file bytes remain slices. Bind execution to this original object
    // and the canonical interpreter path, including across COW edits.
    let bytes = store.files.get(LOADER).ok_or(BAD)?;
    let mut image = Vec::new();
    image.try_reserve_exact(bytes.len()).map_err(|_| BAD)?;
    image.extend_from_slice(bytes);
    finish_linker(store, image)
}

fn finish_linker(store: &mut Store, image: Vec<u8>) -> Result<(), &'static str> {
    let linker = Arc::new(Code::system_linker(Arc::new(image))?);
    store.install(LOADER, Content::program(&linker));
    store.modes.insert(LOADER.into(), 0o555);
    store.modes.insert(INTERPRETER.into(), 0o555);
    store.command_images.insert(INTERPRETER.into(), store.file(INTERPRETER).map_err(|_| BAD)?);
    store.insert("/etc/fonts/fonts.conf", FONTS.to_vec());
    store.mkdir_all("/tmp/fontconfig");
    Ok(())
}

#[cfg(test)]
mod tests;
