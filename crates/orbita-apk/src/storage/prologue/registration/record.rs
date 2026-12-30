//! A bounded, owner-readable sidecar. Only the signed manifest supplies
//! the package name. The path is never a deletion or write destination.
use super::*;
use orbita_fs::{FileVersionView, VolumeInspector};

const MAGIC: &[u8] = b"ORBREF\x01";
// versionCode, APK size, DEX count, certificate and complete file hashes.
const FIELDS: usize = 8 + 8 + 1 + 32 + 32;
const MAX_RECORD: usize = MAGIC.len() + 4 + 52 + 1 + FIELDS + 1024;

pub(super) fn path(id: &str) -> Result<String> {
    if !valid_id(id) {
        return Err(Error::Storage);
    }
    Ok(format!("{DIRECTORY}/{id}.ref"))
}

pub(super) fn external(source: &str) -> Result<()> {
    if !user_apk(source) || source.starts_with("/home/user/Android/") {
        return Err(Error::Storage);
    }
    Ok(())
}

fn encode(plan: &Bootstrap) -> Result<Vec<u8>> {
    expected(
        &plan.attach.as_ref().ok_or(Error::Storage)?.source,
        &plan.package,
        plan.version_code,
        plan.loader()?.files,
        &plan.verified,
    )
}

pub(super) fn expected(
    original: &Origin,
    id: &str,
    version: u64,
    files: usize,
    verified: &crate::VerifiedSignature,
) -> Result<Vec<u8>> {
    external(&original.path)?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(MAX_RECORD)
        .map_err(|_| Error::Limit)?;
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&original.uid.to_le_bytes());
    bytes.extend_from_slice(id.as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(&version.to_le_bytes());
    bytes.extend_from_slice(&(original.size as u64).to_le_bytes());
    bytes.push(u8::try_from(files).map_err(|_| Error::Multidex)?);
    bytes.extend_from_slice(&verified.certificate_sha256);
    bytes.extend_from_slice(&verified.file_sha256);
    bytes.extend_from_slice(original.path.as_bytes());
    Ok(bytes)
}

// Parsing a record grants no authority. Reopening on a cold session must
// authenticate the original and compare *every* byte of encode() again.
pub(super) fn selected<'a>(bytes: &'a [u8], uid: u32, id: &str) -> Result<&'a str> {
    let fields = bytes
        .strip_prefix(MAGIC)
        .and_then(|p| p.strip_prefix(&uid.to_le_bytes()))
        .and_then(|p| p.strip_prefix(id.as_bytes()))
        .and_then(|p| p.strip_prefix(&[0]))
        .ok_or(Error::Changed)?;
    let tail = fields.get(FIELDS..).ok_or(Error::Changed)?;
    let size = u64::from_le_bytes(fields[8..16].try_into().map_err(|_| Error::Changed)?);
    if !(1..=orbita_zip::MAX_MANIFEST_REPORT as u64).contains(&size)
        || !(1..=32).contains(&fields[16])
    {
        return Err(Error::Changed);
    }
    let source = core::str::from_utf8(tail).map_err(|_| Error::Changed)?;
    external(source)?;
    Ok(source)
}

fn home(fs: &mut MemoryVolume, uid: u32) -> Result<DesktopFiles<'_>> {
    DesktopFiles::bind(fs, uid).map_err(|_| Error::Storage)
}

// Check both names under the login's effective rights. No probes may
// supply metadata for another installation or touch its private data.
pub(super) fn available(fs: &mut MemoryVolume, uid: u32, id: &str) -> Result<()> {
    let canonical = installed_path(id).ok_or(Error::Storage)?;
    let view = home(fs, uid)?;
    match view.lookup(DIRECTORY, AccessRequest::EXECUTE) {
        Ok(m) if m.uid == uid && m.is_directory() => {}
        Err(FsError::NotFound) => return Ok(()),
        _ => return Err(Error::Storage),
    }
    if !matches!(
        view.lookup(&canonical, AccessRequest::NONE),
        Err(FsError::NotFound)
    ) || !state::probe_vacant(fs, id)?
    {
        return Err(Error::Changed);
    }
    Ok(())
}

pub(super) fn read(fs: &mut MemoryVolume, uid: u32, name: &str) -> Result<Arc<Vec<u8>>> {
    let view = home(fs, uid)?;
    let meta = view
        .lookup(name, AccessRequest::READ)
        .map_err(|_| Error::Storage)?;
    if !meta.is_file() || meta.uid != uid || meta.size_bytes > MAX_RECORD as u64 {
        return Err(Error::Storage);
    }
    version(fs, name, meta.size_bytes)
}

fn bind(fs: &MemoryVolume, plan: &mut Bootstrap, name: &str, bytes: &Arc<Vec<u8>>) -> Result<()> {
    let record: FileVersionView = fs
        .watch_file_version(name, bytes)
        .and_then(|v| v.open())
        .map_err(|_| Error::Changed)?;
    plan.attach
        .as_mut()
        .and_then(|a| a.file.as_mut())
        .ok_or(Error::Storage)?
        .register(record)
}

fn storage(error: FsError) -> Error {
    match error {
        FsError::NoSpace => Error::Limit,
        _ => Error::Storage,
    }
}

pub(super) fn publish(fs: &mut MemoryVolume, uid: u32, plan: &mut Bootstrap) -> Result<()> {
    let name = path(&plan.package)?;
    available(fs, uid, &plan.package)?;
    let bytes = encode(plan)?;
    let space = fs.space_stats();
    let directory = if fs.stat_path_nofollow(DIRECTORY) == Err(FsError::NotFound) {
        space.block_size.as_u64()
    } else {
        0
    };
    if space.free_bytes() < directory + bytes.len() as u64 {
        return Err(Error::Limit);
    }

    // Exclusive publication in one volume borrow. No callbacks or code
    // from the APK run here. Roll back only names created by this attempt.
    let mut view = home(fs, uid)?;
    let created = match view.lookup(DIRECTORY, AccessRequest::CREATE) {
        Ok(directory) if directory.is_directory() && directory.uid == uid => false,
        Err(FsError::NotFound) => {
            view.mkdir(DIRECTORY, 0o700).map_err(storage)?;
            true
        }
        _ => return Err(Error::Storage),
    };
    let mut published = false;
    let result = (|| {
        let mut view = home(fs, uid)?;
        let out = view
            .open(&name, AccessRequest::WRITE, Some(0o600), true, false, false)
            .map_err(storage)?;
        published = true;
        view.write(out, Some(0), &bytes).map_err(storage)?;
        let saved = read(fs, uid, &name)?;
        if *saved != bytes {
            return Err(Error::Changed);
        }
        bind(fs, plan, &name, &saved)
    })();
    if result.is_err() {
        let mut view = home(fs, uid)?;
        if published {
            view.remove(&name, false).map_err(storage)?;
        }
        if created {
            view.remove(DIRECTORY, true).map_err(storage)?;
        }
    }
    result
}

#[cfg(any(
    test,
    all(
        feature = "startup-probe",
        any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))
    )
))]
pub(super) fn reopen(fs: &mut MemoryVolume, uid: u32, id: &str) -> Check<Bootstrap> {
    let name = path(id)?;
    available(fs, uid, id)?;
    let bytes = read(fs, uid, &name)?;
    let source = selected(&bytes, uid, id)?;
    let mut plan = prepare_file(fs, uid, "", source, true)?;
    if plan.package != id || encode(&plan)? != *bytes {
        return Err(Error::Changed.into());
    }
    bind(fs, &mut plan, &name, &bytes)?;
    Ok(plan)
}

pub(super) fn current(fs: &mut MemoryVolume, uid: u32, plan: &Bootstrap) -> Result<()> {
    let a = plan.attach.as_ref().ok_or(Error::Storage)?;
    let file = a.file.as_ref().ok_or(Error::Storage)?;
    if a.source.uid != uid || !file.registered() {
        return Err(Error::Storage);
    }
    file.check()?;
    available(fs, uid, &plan.package)?;
    let view = home(fs, uid)?;
    let source = view
        .lookup(&a.source.path, AccessRequest::READ)
        .map_err(storage)?;
    let saved = view
        .lookup(&path(&plan.package)?, AccessRequest::READ)
        .map_err(storage)?;
    if saved.uid != uid
        || source.uid != uid
        || source.inode.0 != a.source.inode
        || source.size_bytes != a.source.size as u64
    {
        return Err(Error::Changed);
    }
    file.confirm_directory()
}

pub(super) fn remove(fs: &mut MemoryVolume, uid: u32, id: &str) -> Result<()> {
    let name = path(id)?;
    let bytes = read(fs, uid, &name)?;
    selected(&bytes, uid, id)?;
    home(fs, uid)?.remove(&name, false).map_err(storage)
}
