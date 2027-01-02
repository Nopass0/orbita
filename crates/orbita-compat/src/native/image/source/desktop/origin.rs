//! A closed direct-import profile for an immutable main and a private library.
//! The reader never supplies a search directory, program path, or module bytes.
//! Its distinct reply is neither an ordinary desktop plan nor a helper.
use super::{
    AUX, Arc, Catalog, DiskImage, Error, Gate, HEADER, RECORD, REQUEST, Result, SPLIT_REPLY, Step,
    extra::DesktopSupplement, validate, word,
};
use super::super::pages::Verified;
use orbita_fs::{FileSource, FsError, MemoryVolume};
use sha2::{Digest, Sha256};

#[cfg(feature = "source-desktop-origin-reporter")]
pub mod reporter;

/// Only this exact basename is eligible for the private origin profile.
pub const OWNER: &str = "Discord";
/// Sole private library name resolved within this application's directory.
pub const LIBRARY: &str = "libffmpeg.so";
/// Literal visible program name in the read-only OrbitaFS directory.
pub const OWNER_PATH: &str = "/programs/Discord";
/// Private read-only sibling absent from the public list of applications.
pub const LIBRARY_PATH: &str = "/programs/.Discord.tools/libffmpeg.so";
/// The only script archive eligible for the sealed desktop client.
pub const ARCHIVE: &str = "resources/app.asar";
/// Original archive length. Content is authenticated before any byte is returned.
pub const ARCHIVE_BYTES: usize = 4_271_633;
/// Exact byte count of the 1.0.177 x64 release.
pub const OWNER_BYTES: usize = 219_729_224;
/// Exact byte count of the corresponding media library.
pub const LIBRARY_BYTES: usize = 2_219_880;

const OWNER_PAGES: [u8; 32] = [
    0xa1, 0x44, 0x3b, 0x41, 0x4d, 0x0a, 0x17, 0x0d,
    0x37, 0xf2, 0xd4, 0x29, 0xbf, 0x45, 0xad, 0x0d,
    0x13, 0x10, 0x55, 0x61, 0x8c, 0x38, 0xde, 0xf8,
    0xa7, 0xaa, 0x9b, 0xa5, 0x9b, 0xc9, 0xaf, 0x70,
];
const LIBRARY_PAGES: [u8; 32] = [
    0x9e, 0x51, 0x51, 0x17, 0x81, 0x90, 0x79, 0x4e,
    0xc3, 0x85, 0x98, 0xa8, 0x5d, 0xa6, 0xd1, 0x72,
    0xfa, 0x29, 0x38, 0x10, 0x23, 0x4f, 0x45, 0xb2,
    0x66, 0x63, 0x5b, 0x75, 0xab, 0x66, 0xf3, 0x63,
];

/// Exact optional extension in the same distribution. Never a command.
#[cfg(feature = "source-desktop-origin-addon")]
pub const ADDON: &str = "updater.node";
/// This private slot has no search path or public alias.
#[cfg(feature = "source-desktop-origin-addon")]
pub const ADDON_PATH: &str = "/programs/.Discord.tools/updater.node";
/// Original byte length before any native header is written.
#[cfg(feature = "source-desktop-origin-addon")]
pub const ADDON_BYTES: usize = 5_745_952;
#[cfg(feature = "source-desktop-origin-addon")]
const ADDON_PAGES: [u8; 32] = [
    0x32, 0xb2, 0xaa, 0x41, 0x85, 0x73, 0x1d, 0x52,
    0xc0, 0xfa, 0x4d, 0x03, 0x9a, 0x90, 0xe6, 0x01,
    0xe6, 0xa7, 0x06, 0xa4, 0xe3, 0x10, 0xbf, 0xe5,
    0x0a, 0x4f, 0x53, 0x48, 0x89, 0x44, 0xef, 0x58,
];

const PROFILE: u32 = 7;
const IMPORTS: u64 = 0x7f_ffff_c76f;
const HEADERS: usize = 12;
const USED: usize = REQUEST + AUX * HEADERS;
const LOADS: [[u32; 5]; 4] = [
    [0, 0, 50_327_212, 50_327_212, 4],
    [50_331_648, 50_327_552, 162_072_928, 162_072_928, 5],
    [212_408_672, 212_400_480, 6_317_360, 6_317_728, 6],
    [218_730_496, 218_718_208, 1_007_617, 2_184_148, 6],
];

/// Checked handles for a single, independently authenticated library and owner.
pub struct Pair {
    owner: Arc<dyn FileSource>,
    library: Arc<dyn FileSource>,
    #[cfg(feature = "source-desktop-origin-addon")]
    addon: Option<Arc<dyn FileSource>>,
    #[cfg(feature = "source-desktop-origin-reporter")]
    reporter: Option<Arc<dyn FileSource>>,
}

fn bind(
    source: Arc<dyn FileSource>, table: &'static [u8], size: usize, pin: [u8; 32],
) -> core::result::Result<Arc<dyn FileSource>, FsError> {
    if table.len() != size.div_ceil(4096) * 32 || Sha256::digest(table)[..] != pin {
        return Err(FsError::Corrupted);
    }
    Ok(Arc::new(Verified::new(source, table, size)?))
}

impl Pair {
    /// Authenticate both sets of page digests before publishing either file.
    /// No payload is fetched. All future reads use the returned handles.
    fn new(
        owner: Arc<dyn FileSource>, pages: &'static [u8],
        library: Arc<dyn FileSource>, library_pages: &'static [u8],
    ) -> core::result::Result<Self, FsError> {
        if Arc::ptr_eq(&owner, &library) { return Err(FsError::Corrupted); }
        let pair = Self {
            owner: bind(owner, pages, OWNER_BYTES, OWNER_PAGES)?,
            library: bind(library, library_pages, LIBRARY_BYTES, LIBRARY_PAGES)?,
            #[cfg(feature = "source-desktop-origin-addon")]
            addon: None,
            #[cfg(feature = "source-desktop-origin-reporter")]
            reporter: None,
        };
        if !pair.available() { return Err(FsError::InvalidHandle); }
        Ok(pair)
    }

    /// Install into two vacant slots of the frozen volume. Only the handles
    /// returned by OrbitaFS after installation identify these exact inodes.
    pub fn install(
        fs: &mut MemoryVolume,
        owner: Arc<dyn FileSource>, pages: &'static [u8],
        library: Arc<dyn FileSource>, library_pages: &'static [u8],
    ) -> core::result::Result<Self, FsError> {
        Self::new(owner, pages, library, library_pages)?.mount(fs)
    }

    /// Only the fixed owner and media pair can carry this separately
    /// authenticated addon. Prove all three tables before publishing a file.
    #[cfg(feature = "source-desktop-origin-addon")]
    pub fn install_with_addon(
        fs: &mut MemoryVolume,
        owner: Arc<dyn FileSource>, pages: &'static [u8],
        library: Arc<dyn FileSource>, library_pages: &'static [u8],
        addon: Arc<dyn FileSource>, addon_pages: &'static [u8],
    ) -> core::result::Result<Self, FsError> {
        Self::with_extension(owner, pages, library, library_pages, addon, addon_pages)?.mount(fs)
    }

    #[cfg(feature = "source-desktop-origin-addon")]
    fn with_extension(
        owner: Arc<dyn FileSource>, pages: &'static [u8],
        library: Arc<dyn FileSource>, library_pages: &'static [u8],
        addon: Arc<dyn FileSource>, addon_pages: &'static [u8],
    ) -> core::result::Result<Self, FsError> {
        if Arc::ptr_eq(&owner, &addon) || Arc::ptr_eq(&library, &addon) {
            return Err(FsError::Corrupted);
        }
        let mut pair = Self::new(owner, pages, library, library_pages)?;
        pair.addon = Some(bind(addon, addon_pages, ADDON_BYTES, ADDON_PAGES)?);
        Ok(pair)
    }

    fn mount(self, fs: &mut MemoryVolume) -> core::result::Result<Self, FsError> {
        let paths = [OWNER_PATH, LIBRARY_PATH].into_iter();
        #[cfg(feature = "source-desktop-origin-addon")]
        let paths = paths.chain(self.addon.as_ref().map(|_| ADDON_PATH));
        #[cfg(feature = "source-desktop-origin-reporter")]
        let paths = paths.chain(self.reporter.as_ref().map(|_| reporter::PATH));
        for path in paths {
            match fs.stat_path_nofollow(path) {
                Err(FsError::NotFound) => {}
                Err(e) => return Err(e),
                Ok(_) => return Err(FsError::AlreadyExists),
            }
        }
        fs.install_source(OWNER_PATH, OWNER_BYTES, self.owner)?;
        if let Err(e) = fs.install_source(LIBRARY_PATH, LIBRARY_BYTES, self.library) {
            let _ = fs.remove_path(OWNER_PATH);
            return Err(e);
        }
        #[cfg(feature = "source-desktop-origin-addon")]
        if let Some(source) = &self.addon
            && let Err(e) = fs.install_source(ADDON_PATH, ADDON_BYTES, source.clone())
        {
            let _ = fs.remove_path(LIBRARY_PATH);
            let _ = fs.remove_path(OWNER_PATH);
            return Err(e);
        }
        #[cfg(feature = "source-desktop-origin-reporter")]
        if let Some(source) = &self.reporter
            && let Err(e) = fs.install_source(reporter::PATH, reporter::BYTES, source.clone())
        {
            if self.addon.is_some() { let _ = fs.remove_path(ADDON_PATH); }
            let _ = fs.remove_path(LIBRARY_PATH);
            let _ = fs.remove_path(OWNER_PATH);
            return Err(e);
        }
        let result = (|| {
            let pair = Self {
                owner: fs.file_source(OWNER_PATH)?,
                library: fs.file_source(LIBRARY_PATH)?,
                #[cfg(feature = "source-desktop-origin-addon")]
                addon: self.addon.as_ref().map(|_| fs.file_source(ADDON_PATH)).transpose()?,
                #[cfg(feature = "source-desktop-origin-reporter")]
                reporter: self.reporter.as_ref().map(|_| fs.file_source(reporter::PATH)).transpose()?,
            };
            if !pair.available() { return Err(FsError::InvalidHandle); }
            Ok(pair)
        })();
        if result.is_err() {
            #[cfg(feature = "source-desktop-origin-reporter")]
            if self.reporter.is_some() { let _ = fs.remove_path(reporter::PATH); }
            #[cfg(feature = "source-desktop-origin-addon")]
            if self.addon.is_some() { let _ = fs.remove_path(ADDON_PATH); }
            let _ = fs.remove_path(LIBRARY_PATH);
            let _ = fs.remove_path(OWNER_PATH);
        }
        result
    }

    /// Immutable installed owner handle to check by allocation identity.
    pub fn owner(&self) -> &Arc<dyn FileSource> { &self.owner }

    /// Immutable private handle. Access alone confers no executable mapping.
    pub fn library(&self) -> &Arc<dyn FileSource> { &self.library }

    /// Exact installed extension, if requested by the boot profile.
    #[cfg(feature = "source-desktop-origin-addon")]
    pub fn addon(&self) -> Option<&Arc<dyn FileSource>> { self.addon.as_ref() }

    /// Recheck original version lengths and their revocation state.
    pub fn available(&self) -> bool {
        #[cfg(feature = "source-desktop-origin-reporter")]
        if self.reporter().is_some_and(|f| {
            self.addon.is_none() || f.range_failed() || f.range_len() != Some(reporter::BYTES)
        }) {
            return false;
        }
        #[cfg(feature = "source-desktop-origin-addon")]
        if self.addon().is_some_and(|f| f.range_failed() || f.range_len() != Some(ADDON_BYTES)) {
            return false;
        }
        self.owner.range_len() == Some(OWNER_BYTES) && !self.owner.range_failed()
            && self.library.range_len() == Some(LIBRARY_BYTES) && !self.library.range_failed()
    }
}

/// An exact owner image, accepted only with the original private dependency.
/// The caller must recheck both disk identities at dispatch.
pub struct Program {
    image: DiskImage,
    library: Arc<dyn FileSource>,
    #[cfg(feature = "source-desktop-origin-addon")]
    addon: Option<Arc<dyn FileSource>>,
}

impl Program {
    /// Borrow the verified owner ranges for a single native launch.
    pub fn image(&self) -> &DiskImage { &self.image }

    /// Borrow the private module source retained through admission.
    pub fn library(&self) -> &Arc<dyn FileSource> { &self.library }

    /// Exact installed extension, if requested by the boot profile.
    #[cfg(feature = "source-desktop-origin-addon")]
    pub fn addon(&self) -> Option<&Arc<dyn FileSource>> { self.addon.as_ref() }
}

fn plan(size: usize, used: usize, reply: &[u8]) -> Result<super::Plan> {
    if size != OWNER_BYTES || used != USED || reply.len() != SPLIT_REPLY
        || word(reply, 12) as usize != HEADERS || word(reply, 16) != 4
        || word(reply, 20) != PROFILE || reply[SPLIT_REPLY - 8..] != IMPORTS.to_le_bytes()
        || !reply[HEADER..SPLIT_REPLY - 8].chunks_exact(RECORD).zip(LOADS).all(|(row, expected)| {
            expected.iter().enumerate().all(|(i, &value)| word(row, i * 4) == value)
        })
    {
        return Err(Error::Layout);
    }
    validate(
        size, used, reply, 218_698_416..218_699_392,
        [736..764, 339_308..340_336], Some(1_299_812..1_300_750),
        Catalog(PROFILE, IMPORTS),
        #[cfg(feature = "source-desktop-tool")] None,
    )
}

impl Gate {
    pub(in crate::native) fn finish_origin(
        self, source: Arc<dyn FileSource>, size: usize, used: usize, reply: &[u8],
        files: &Pair, extra: DesktopSupplement,
    ) -> Result<Program> {
        if self.step != Step::Done || self.input != used || self.output != reply.len()
            || !Arc::ptr_eq(&source, files.owner()) || !files.available() || !extra.available()
            || Arc::ptr_eq(&source, extra.archive()) || Arc::ptr_eq(files.library(), extra.archive())
            || self.extra != Some(218_698_416..218_699_392)
        {
            return Err(Error::Layout);
        }
        #[cfg(feature = "source-desktop-origin-addon")]
        if files.addon().is_some_and(|f| Arc::ptr_eq(f, extra.archive())) {
            return Err(Error::Layout);
        }
        #[cfg(feature = "source-desktop-origin-reporter")]
        if files.reporter().is_some_and(|f| Arc::ptr_eq(f, extra.archive())) {
            return Err(Error::Layout);
        }
        let metadata = self.desktop.ok_or(Error::Format)?;
        #[cfg(feature = "source-desktop-tool")]
        if metadata.1.is_some() { return Err(Error::Format); }
        if metadata.0 != [Some(736..764), Some(339_308..340_336), Some(1_299_812..1_300_750)] {
            return Err(Error::Layout);
        }
        let image = DiskImage::seal(source, plan(size, used, reply)?, Some(extra))?;
        if !files.available() || !image.supplement().is_some_and(DesktopSupplement::available) {
            return Err(Error::Layout);
        }
        Ok(Program {
            image, library: files.library().clone(),
            #[cfg(feature = "source-desktop-origin-addon")]
            addon: files.addon().cloned(),
        })
    }
}

#[cfg(test)]
mod tests;
