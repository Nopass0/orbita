//! Per-profile APK storage. Only the desktop and shell have access to this
//! module. A running Activity never receives a filesystem handle.
use super::*;
#[cfg(any(test, feature = "stream-launch"))]
pub(crate) mod prologue;
#[cfg(test)]
pub(crate) use prologue::prepare as prepare_probe;
#[cfg(all(feature = "startup-probe-usb", target_os = "uefi"))]
pub use prologue::usb::attach_usb_source;
mod state;
use orbita_fs::{AccessRequest, DesktopFiles, FileSource, FsError, MemoryVolume};
#[cfg(all(
    feature = "startup-probe",
    any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))
))]
pub use prologue::{ProbeSession, probe_command, probe_command_with_zone};
#[cfg(feature = "stream-launch")]
pub use prologue::{StreamAction, StreamReview, StreamStop, stream_catalog, stream_review};
pub(crate) use state::Binding;
pub use state::{preferences, save_preferences};

/// Sum of reviewed APK files admitted by the installer in one profile.
pub const MAX_TOTAL: usize = 24 * 1024 * 1024;

fn require_directory(fs: &MemoryVolume, path: &str) -> Result<()> {
    if fs.stat_path_nofollow(path).is_ok_and(|m| m.is_directory()) {
        Ok(())
    } else {
        Err(Error::Storage)
    }
}

fn literal_size(fs: &MemoryVolume, path: &str, limit: usize) -> Result<u64> {
    if !user_apk(path) {
        return Err(Error::Storage);
    }
    for (end, _) in path.match_indices('/').skip(1) {
        require_directory(fs, &path[..end])?
    }
    let meta = fs.stat_path_nofollow(path).map_err(|_| Error::Storage)?;
    if !meta.is_file() {
        return Err(Error::Storage);
    }
    if meta.size_bytes > limit as u64 {
        return Err(Error::Limit);
    }
    Ok(meta.size_bytes)
}

// A range borrowed from the volume keeps a deferred file resident until
// the next mutation. Let the actual readers own this version instead.
fn version(fs: &MemoryVolume, path: &str, size: u64) -> Result<Arc<Vec<u8>>> {
    let bytes = fs.file_version(path).map_err(|_| Error::Storage)?;
    if bytes.len() as u64 != size {
        return Err(Error::Changed);
    }
    Ok(bytes)
}

fn literal(fs: &MemoryVolume, path: &str, limit: usize) -> Result<Arc<Vec<u8>>> {
    version(fs, path, literal_size(fs, path, limit)?)
}

/// Read an immutable file snapshot after checking the entire directory
/// chain and rejecting symbolic links and files with multiple names.
pub fn snapshot(fs: &MemoryVolume, path: &str) -> Result<Arc<Vec<u8>>> {
    let size = literal_size(fs, path, MAX_APK)?;
    // Reject aliases before starting any I/O, in the same volume borrow.
    fs.metadata_single_file(path).map_err(|_| Error::Storage)?;
    version(fs, path, size)
}

// Only the non-executable displays may use the larger ZIP limits.
enum Review {
    Resident(Arc<Vec<u8>>),
    Ranges(usize, Arc<dyn FileSource>),
}

fn review(fs: &MemoryVolume, path: &str) -> Result<Review> {
    let size = literal_size(fs, path, orbita_zip::MAX_MANIFEST_REPORT)?;
    fs.metadata_single_file(path).map_err(|_| Error::Storage)?;
    match fs.file_source(path) {
        Ok(source) if source.range_failed() => Err(Error::Storage),
        // Preserve resource labels, icons and header diagnostics within
        // the ordinary index limit. Never load a larger deferred file.
        Ok(source) if size > orbita_zip::MAX_INDEX as u64 => {
            if source.range_len() != Some(size as usize) {
                return Err(Error::Storage);
            }
            Ok(Review::Ranges(size as usize, source))
        }
        Ok(_) | Err(FsError::Unsupported) => Ok(Review::Resident(version(fs, path, size)?)),
        Err(_) => Err(Error::Storage),
    }
}

/// Pin just one regular, non-aliased file for incremental read-only review.
/// A large owner-bound Phone review can retain a weak version watch or
/// page digests and bounded ZIP locations for a separately confirmed action. It cannot
/// widen the executable snapshot limit or transfer authority to another file.
pub fn preview(fs: &MemoryVolume, path: &str) -> Result<Preview> {
    #[cfg(feature = "stream-launch")]
    if !path.starts_with("/home/user/Android/") {
        let size = literal_size(fs, path, orbita_zip::MAX_MANIFEST_REPORT)?;
        if size > MAX_APK as u64 {
            return Preview::for_owner(fs, path, size as usize);
        }
    }
    match review(fs, path)? {
        Review::Ranges(size, source) => Preview::from_ranges(size, source),
        Review::Resident(bytes) => Preview::new(bytes),
    }
}

/// Fallback for a file that exceeds the ordinary review limits. The
/// read pin expires here. Only display metadata crosses into the UI.
pub fn metadata(fs: &MemoryVolume, path: &str) -> Result<(Info, usize)> {
    match review(fs, path)? {
        Review::Ranges(size, source) => {
            let info = Info::manifest_report_at(size, |at, out| source.read_at(at, out).ok())?;
            if source.range_failed() || source.range_len() != Some(size) {
                return Err(Error::Storage);
            }
            Ok((info, size))
        }
        Review::Resident(bytes) => {
            let info = match Info::preview(&bytes) {
                Err(Error::Limit) => Info::manifest_report_at(bytes.len(), |at, out| {
                    out.copy_from_slice(bytes.get(at..at.checked_add(out.len())?)?);
                    Some(out.len())
                })?,
                other => other?,
            };
            Ok((info, bytes.len()))
        }
    }
}

/// Read a local manifest without forcing a deferred file into memory.
/// Requires a literal, unaliased regular file. Resident files already have
/// a complete, immutable snapshot, so borrow their ZIP directory in place.
/// A cold source without range support must use the ordinary inspect path.
pub fn manifest(fs: &MemoryVolume, path: &str) -> Result<Info> {
    let size = literal_size(fs, path, orbita_zip::MAX_INDEX)?;
    fs.metadata_single_file(path).map_err(|_| Error::Storage)?;
    match fs.file_source(path) {
        Ok(source) => Info::manifest_at(size as usize, |at, out| source.read_at(at, out).ok()),
        Err(FsError::Unsupported) => {
            let data = version(fs, path, size)?;
            let raw = orbita_zip::Index::open(&data)?
                .metadata("AndroidManifest.xml")?
                .ok_or(Error::Manifest)?;
            Info::manifest(&raw)
        }
        Err(_) => Err(Error::Storage),
    }
}

/// Resolve the manifest entry's constructor references in one unaliased
/// local file. Deferred sources must support ranges. This is a read-only,
/// unauthenticated structure query, never an installation or launch check.
pub fn activity_links(fs: &MemoryVolume, path: &str) -> Result<ActivityLinks> {
    let size = literal_size(fs, path, orbita_zip::MAX_INDEX)?;
    fs.metadata_single_file(path).map_err(|_| Error::Storage)?;
    match fs.file_source(path) {
        Ok(source) => ActivityLinks::read_at(size as usize, |at, out| source.read_at(at, out).ok()),
        Err(FsError::Unsupported) => {
            let bytes = version(fs, path, size)?;
            ActivityLinks::read_at(bytes.len(), |at, out| {
                out.copy_from_slice(bytes.get(at..at.checked_add(out.len())?)?);
                Some(out.len())
            })
        }
        Err(_) => Err(Error::Storage),
    }
}

/// Verify the full APK v2 signature and inspect primary DEX entry classes.
/// Deferred files supply exact ranges only. A failed range is never retried
/// with a whole-file load. This query cannot install or launch the package.
pub fn signed_startup(
    fs: &MemoryVolume,
    path: &str,
) -> core::result::Result<SignedStartup, SignatureError> {
    signed(fs, path, |size, read| SignedStartup::read_at(size, read))
}

/// Verify one local APK and review inter-DEX constructor and lifecycle
/// references. A cold source must support ranges. No launch is requested.
pub fn signed_modules(
    fs: &MemoryVolume,
    path: &str,
) -> core::result::Result<SignedModules, SignatureError> {
    signed(fs, path, |size, read| SignedModules::read_at(size, read))
}

/// Resolve APK-local binary class names from a single v2-verified file.
/// Deferred files remain range-only. No class initialization is requested.
pub fn signed_class_path(
    fs: &MemoryVolume,
    path: &str,
) -> core::result::Result<SignedClassPath, SignatureError> {
    signed(fs, path, |size, read| SignedClassPath::read_at(size, read))
}

fn signed<T>(
    fs: &MemoryVolume,
    path: &str,
    inspect: impl FnOnce(
        usize,
        &mut dyn FnMut(usize, &mut [u8]) -> Option<usize>,
    ) -> core::result::Result<T, SignatureError>,
) -> core::result::Result<T, SignatureError> {
    let size = literal_size(fs, path, orbita_zip::MAX_MANIFEST_REPORT)?;
    fs.metadata_single_file(path).map_err(|_| Error::Storage)?;
    match fs.file_source(path) {
        Ok(source) => inspect(size as usize, &mut |at, out| source.read_at(at, out).ok()),
        Err(FsError::Unsupported) => {
            let bytes = version(fs, path, size)?;
            inspect(bytes.len(), &mut |at, out| {
                out.copy_from_slice(bytes.get(at..at.checked_add(out.len())?)?);
                Some(out.len())
            })
        }
        Err(_) => Err(Error::Storage.into()),
    }
}

/// Inspect a local manifest without copying the full file or executing DEX.
pub fn inspect(fs: &MemoryVolume, path: &str) -> Result<Info> {
    Info::inspect(literal(fs, path, MAX_APK)?.as_slice())
}

/// Inspect the same local manifest, resolving its label in one language.
pub fn inspect_language(fs: &MemoryVolume, path: &str, tag: &str) -> Result<Info> {
    Info::inspect_language(literal(fs, path, MAX_APK)?.as_slice(), tag)
}

fn entries(fs: &MemoryVolume) -> Result<(Vec<String>, u64)> {
    for path in ["/home", "/home/user", DIRECTORY] {
        match fs.stat_path_nofollow(path) {
            Err(FsError::NotFound) => return Ok((Vec::new(), 0)),
            Ok(meta) if meta.is_directory() => {}
            _ => return Err(Error::Storage),
        }
    }
    let mut names = Vec::new();
    let mut total = 0u64;
    for item in fs.list_path(DIRECTORY).map_err(|_| Error::Storage)?.entries {
        if !item.metadata.is_file() {
            continue;
        }
        let Some(id) = item.name.strip_suffix(".apk").filter(|id| valid_id(id)) else {
            continue;
        };
        if names.len() == MAX_INSTALLED {
            return Err(Error::Limit);
        }
        total = total.saturating_add(item.metadata.size_bytes);
        names.push(String::from(id));
    }
    Ok((names, total))
}

/// Read launcher and share-target metadata from the current profile only. Names are
/// validated package IDs, never arbitrary file paths from a menu skin.
pub fn shortcut(fs: &MemoryVolume, id: &str, language: &str) -> Result<Shortcut> {
    let path = installed_path(id).ok_or(Error::Storage)?;
    Shortcut::entry(literal(fs, &path, MAX_APK)?.as_slice(), id, language)
}

/// Names of files eligible for review. A launch always checks the current
/// snapshot, manifest, DEX and selected package identity again.
pub fn catalog(fs: &MemoryVolume) -> Result<Vec<String>> {
    entries(fs).map(|(names, _)| names)
}

// Use only the actual desktop owner, even while the shell is elevated.
// The caller chooses the two fixed directories, never a path from DEX.
fn private_directory<'a>(fs: &'a mut MemoryVolume, root: &str) -> Result<DesktopFiles<'a>> {
    let uid = fs
        .desktop_owned("/home/user", AccessRequest::EXECUTE)
        .map_err(|_| Error::Storage)?
        .uid;
    let mut home = DesktopFiles::bind(fs, uid).map_err(|_| Error::Storage)?;
    if home.lookup(root, AccessRequest::NONE) == Err(FsError::NotFound) {
        home.mkdir(root, 0o700).map_err(|_| Error::Storage)?;
    }
    let dir = home
        .lookup(root, AccessRequest::CREATE)
        .map_err(|_| Error::Storage)?;
    if !dir.is_directory() || dir.uid != uid {
        return Err(Error::Storage);
    }
    Ok(home)
}

fn owned(fs: &MemoryVolume, path: &str, access: AccessRequest) -> Result<()> {
    fs.desktop_owned(path, access)
        .map(|_| ())
        .map_err(|_| Error::Storage)
}

/// Install only a compatible, explicitly confirmed snapshot. Never replace
/// a user file, a symbolic link, an old version or an unreviewed package.
pub fn install(fs: &mut MemoryVolume, package: &Package) -> Result<()> {
    package.installable()?;
    if package.previous.is_some() {
        return Err(Error::Changed);
    }
    let id = &package.info().id;
    let dest = installed_path(id).ok_or(Error::Storage)?;
    let (names, total) = entries(fs)?;
    if names.iter().any(|name| name == id) {
        return Err(Error::Changed);
    }
    #[cfg(feature = "stream-launch")]
    prologue::room(fs, id, names.len())?;
    if names.len() >= MAX_INSTALLED
        || total.saturating_add(package.size() as u64) > MAX_TOTAL as u64
    {
        return Err(Error::Limit);
    }

    if fs.stat_path_nofollow(&dest) != Err(FsError::NotFound) {
        return Err(Error::Changed);
    }
    let prior = state::prior(fs, id)?;
    private_directory(fs, DIRECTORY)?
        .create_private_version(&dest, Arc::clone(&package.bytes))
        .map_err(|_| Error::Storage)?;
    // A manual file removal may have left an old preferences record.
    // Explicit reinstallation, even of identical bytes, must start fresh.
    if let Some(path) = prior
        && fs.remove_path(&path).is_err()
    {
        let _ = fs.remove_path(&dest);
        return Err(Error::Storage);
    }
    Ok(())
}

/// Replace only the exact, single-link, older package from the review.
/// The private preferences are rebound to the new bytes in the same
/// volume borrow. No third-party call can run between these operations.
pub fn update(fs: &mut MemoryVolume, package: &Package) -> Result<()> {
    package.installable()?;
    let old = package.previous.as_ref().ok_or(Error::Changed)?;
    let id = &package.info.id;
    let dest = installed_path(id).ok_or(Error::Storage)?;
    // Comparing the pinned immutable file version is constant-time and
    // fails closed even after a remove/reinstall of identical bytes.
    owned(fs, &dest, AccessRequest::READ_WRITE).map_err(|_| Error::Changed)?;
    let current = snapshot(fs, &dest).map_err(|_| Error::Changed)?;
    if !Arc::ptr_eq(&current, &old.bytes) {
        return Err(Error::Changed);
    }
    let (_, total) = entries(fs)?;
    let updated = total
        .checked_sub(old.bytes.len() as u64)
        .and_then(|n| n.checked_add(package.size() as u64))
        .ok_or(Error::Limit)?;
    if updated > MAX_TOTAL as u64 {
        return Err(Error::Limit);
    }
    let private = state::migration(fs, id, old.fingerprint, package.fingerprint)?;
    fs.install_version(&dest, Arc::clone(&package.bytes))
        .map_err(|_| Error::Storage)?;
    if let Some((path, prefs)) = private
        && fs.install_version(&path, prefs).is_err()
    {
        // The old APK version was already pinned. Restoring it needs no
        // heap allocation or additional space beyond the original usage.
        fs.install_version(&dest, Arc::clone(&old.bytes))
            .map_err(|_| Error::Storage)?;
        return Err(Error::Storage);
    }
    Ok(())
}

/// Confirm the visible installation still matches the immutable review.
/// This prevents deleting or opening a subsequently replaced file.
pub fn current(fs: &MemoryVolume, package: &Package) -> Result<()> {
    let dest = installed_path(&package.info().id).ok_or(Error::Storage)?;
    let current = snapshot(fs, &dest)?;
    if !Arc::ptr_eq(&current, &package.bytes) && current != package.bytes {
        return Err(Error::Changed);
    }
    Ok(())
}

/// Remove only the confirmed installation. No archive contents or other
/// user files are ever selected using paths originating inside an APK.
pub fn remove(fs: &mut MemoryVolume, package: &Package) -> Result<()> {
    let dest = installed_path(&package.info().id).ok_or(Error::Storage)?;
    owned(fs, DIRECTORY, AccessRequest::CREATE)?;
    owned(fs, &dest, AccessRequest::READ)?;
    current(fs, package)?;
    if let Some(path) = state::prior(fs, &package.info().id)? {
        fs.remove_path(&path).map_err(|_| Error::Storage)?;
    }
    fs.remove_path(&dest).map_err(|_| Error::Storage)
}

/// Dispatch a single confirmed foreground operation from the trusted host.
pub fn apply(fs: &mut MemoryVolume, op: Operation, package: &Package) -> Result<()> {
    match op {
        Operation::Install => install(fs, package),
        Operation::Update => update(fs, package),
        Operation::Check => package.installable().and_then(|_| current(fs, package)),
        Operation::Remove => remove(fs, package),
    }
}
