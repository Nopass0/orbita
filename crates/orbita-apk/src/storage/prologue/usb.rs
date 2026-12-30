//! Explicit x86 test profile. Only the already protected desktop volume
//! is eligible. Its directory entry is a candidate, never proof of trust.
use super::*;
use orbita_fs::{
    InodePermissions,
    fat::{
        FatDirEntry,
        frozen::{FatReadMount, ReadPartition},
    },
};

const ENTRY: &str = "TGFOSS.APK";
const DOWNLOADS: &str = "/home/user/Загрузки";
pub(super) const SOURCE: &str = "/home/user/Загрузки/Telegram.apk";
const LENGTH: usize = 125_978_938;
const OWNER: u32 = 1000;
const FILE: [u8; 32] = [
    0x89, 0x7c, 0x16, 0xa8, 0xdc, 0xad, 0xfb, 0xd2, 0x0b, 0x2b, 0xc7, 0x2a, 0x92, 0x09, 0x6e, 0xcb,
    0x61, 0xdb, 0x1b, 0x26, 0xca, 0xda, 0xa3, 0xc2, 0x09, 0x31, 0x50, 0x72, 0xbc, 0xbe, 0xcb, 0xbd,
];
const CERTIFICATE: [u8; 32] = [
    0xfb, 0x5b, 0x16, 0x08, 0x98, 0x5f, 0xc7, 0x0c, 0x1f, 0xc8, 0xab, 0x24, 0xcf, 0x63, 0x27, 0x01,
    0xf7, 0x70, 0x46, 0x0c, 0x72, 0x0b, 0xc1, 0x8e, 0x35, 0x02, 0xdd, 0xff, 0x30, 0x65, 0xbd, 0x44,
];

// The ASCII terminal command cannot take a path, follow a replacement
// resident file or select the same spelling in a different user's home.
pub(super) fn selected(fs: &MemoryVolume, uid: u32) -> Check<&'static str> {
    if uid != OWNER
        || !fs
            .file_source(SOURCE)
            .is_ok_and(|f| !f.range_failed() && f.range_len() == Some(LENGTH))
    {
        return Err(Error::Storage.into());
    }
    Ok(SOURCE)
}

// Use the full-file hash from the required signature pass. This is also
// checked on cold reopen and direct prologue, before any native entry.
pub(super) fn require_pinned(plan: &Bootstrap) -> Check<()> {
    if plan.verified.file_sha256 != FILE
        || plan.verified.certificate_sha256 != CERTIFICATE
        || plan.package != "org.telegram.messenger.beta"
        || plan.version_code != 49279
    {
        return Err(Error::Changed.into());
    }
    Ok(())
}

fn select(files: &[FatDirEntry]) -> core::result::Result<&FatDirEntry, FsError> {
    let mut found = files.iter().filter(|f| f.name.eq_ignore_ascii_case(ENTRY));
    let file = found.next().ok_or(FsError::NotFound)?;
    if file.is_dir
        || file.size as usize != LENGTH
        || file.first_cluster < 2
        || found.next().is_some()
        || files
            .iter()
            .filter(|f| f.first_cluster == file.first_cluster)
            .count()
            != 1
    {
        return Err(FsError::Corrupted);
    }
    Ok(file)
}

/// Project a deferred, owner-readable APK into the first user's downloads
/// before login on a protected USB test boot. Never replace an existing path.
/// Discovery reads only directory metadata. Signature verification and DEX
/// admission require a separate explicit command from the active owner.
pub fn attach_usb_source<D: ReadPartition + 'static>(
    fs: &mut MemoryVolume,
    mount: &FatReadMount<D>,
) -> core::result::Result<(), FsError> {
    if fs.desktop_epoch().1 != 0 {
        return Err(FsError::Busy);
    }
    let entry = mount
        .with_volume(|fat| select(&fat.list_dir("/").map_err(|_| FsError::Corrupted)?).cloned())?;
    let file = mount.deferred(&format!("/{}", entry.name), &entry)?;
    fs.create_dir_all(DOWNLOADS)?;
    if !matches!(fs.stat_path_nofollow(SOURCE), Err(FsError::NotFound)) {
        return Err(FsError::AlreadyExists);
    }
    fs.install_source(SOURCE, LENGTH, Arc::new(file))?;
    let result = fs
        .set_owner_path(SOURCE, OWNER, OWNER)
        .and_then(|_| fs.set_permissions_path(SOURCE, InodePermissions(0o400)))
        .and_then(|_| mount.is_live().then_some(()).ok_or(FsError::InvalidHandle));
    if result.is_err() {
        let _ = fs.remove_path(SOURCE);
    }
    result
}

#[cfg(test)]
mod tests;
