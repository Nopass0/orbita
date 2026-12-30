//! Interactive, owner-bound installation by reference. The preview already
//! checked every signed byte. Only a separate user decision may expand DEX,
//! publish a record, remove it or enter the native Application event.
use super::*;
use crate::signature::CheckedPages;
use orbita_fs::{FileAccessWatch, FileVersionView};

pub use crate::activity::prologue::StreamStop;

/// A distinct confirmed action on the file shown on the current card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamAction {
    /// Verify the DEX members and publish an owner-only reference.
    Install,
    /// Enter a fresh native event. No file writes or permission grants.
    Open,
    /// Remove only this exact registration. Keep the original file.
    Remove,
}

/// One immutable APK identity and its revocable verification state. A
/// cached plan contains no event objects, open streams or grants.
pub struct StreamReview {
    source: Origin,
    epoch: (usize, u64),
    watch: FileAccessWatch,
    id: String,
    version: u64,
    files: usize,
    verified: VerifiedSignature,
    receipt: Option<FileVersionView>,
    pending: Option<CheckedPages>,
    linked: Option<Box<Bootstrap>>,
}

/// Consume the page digests of a complete review, bound to the same login
/// and source. A general metadata preview never confers access. This step
/// does not unpack a DEX, write the volume or start an application.
pub fn stream_review(
    fs: &mut MemoryVolume,
    path: &str,
    preview: &mut Preview,
) -> Result<Option<StreamReview>> {
    let Some(pages) = preview.take_pages(fs, path)? else {
        return Ok(None);
    };
    record::external(path)?;
    let id = &preview.info.id;
    let size = preview.size();
    let files = preview.info.dex_files;
    if size <= MAX_APK || !(1..=32).contains(&files) || !valid_id(id) {
        return Ok(None);
    }
    let entry = fs
        .desktop_owned(path, AccessRequest::READ)
        .map_err(|_| Error::Storage)?;
    if !entry.is_file() || entry.size_bytes != size as u64 {
        return Err(Error::Changed);
    }
    let source = Origin {
        uid: entry.uid,
        inode: entry.inode.0,
        size,
        path: path.into(),
    };
    let watch = fs.watch_desktop_read(path).map_err(|_| Error::Storage)?;
    let Some(Signature::V2(certificate_sha256)) = preview.signature() else {
        return Err(Error::Integrity);
    };
    let verified = VerifiedSignature {
        certificate_sha256,
        file_sha256: preview.file_sha256().ok_or(Error::Integrity)?,
    };
    let version = preview.info.long_version_code();
    record::available(fs, entry.uid, id)?;
    let reference = record::path(id)?;
    let receipt = match fs.stat_path_nofollow(&reference) {
        Err(FsError::NotFound) => None,
        Ok(_) => {
            let bytes = record::read(fs, entry.uid, &reference)?;
            if *bytes != record::expected(&source, id, version, files, &verified)? {
                return Err(Error::Changed);
            }
            Some(
                fs.watch_file_version(&reference, &bytes)
                    .and_then(|v| v.open())
                    .map_err(|_| Error::Changed)?,
            )
        }
        _ => return Err(Error::Storage),
    };
    Ok(Some(StreamReview {
        source,
        epoch: fs.desktop_epoch(),
        watch,
        id: id.clone(),
        version,
        files,
        verified,
        receipt,
        pending: Some(pages),
        linked: None,
    }))
}

impl StreamReview {
    /// A record was either published for this source or checked against it.
    /// The actual operation still rechecks both versions and the owner.
    pub fn registered(&self) -> bool {
        self.receipt.is_some() || self.bound().is_some_and(ProbeFile::registered)
    }

    /// Revoke a stale card without another pathname lookup or media read.
    pub fn current(&self, path: &str) -> bool {
        self.source.path == path
            && self.watch.check().is_ok()
            && self
                .receipt
                .as_ref()
                .is_none_or(|v| v.with_bytes(|_| ()).is_ok())
            && (self.pending.is_some() || self.bound().is_some_and(|f| f.check().is_ok()))
    }

    fn bound(&self) -> Option<&ProbeFile> {
        self.linked.as_ref()?.attach.as_ref()?.file.as_ref()
    }

    fn check(&self, fs: &mut MemoryVolume) -> Result<()> {
        if self.epoch != fs.desktop_epoch() || !self.current(&self.source.path) {
            return Err(Error::Changed);
        }
        let owned = fs
            .desktop_owned(&self.source.path, AccessRequest::READ)
            .map_err(|_| Error::Storage)?;
        if owned.uid != self.source.uid
            || owned.inode.0 != self.source.inode
            || owned.size_bytes != self.source.size as u64
        {
            return Err(Error::Changed);
        }
        record::available(fs, self.source.uid, &self.id)
    }

    fn link(&mut self, fs: &MemoryVolume) -> Result<&mut Bootstrap> {
        if let Some(proof) = self.pending.take() {
            let path = &self.source.path;
            let input = match fs.file_source(path) {
                Ok(handle) => Selection::Deferred(
                    fs.watch_file_source(path, &handle)
                        .map_err(|_| Error::Changed)?,
                ),
                Err(FsError::Unsupported) => {
                    let bytes = version(fs, path, self.source.size as u64)?;
                    Selection::Resident(
                        fs.watch_file_version(path, &bytes)
                            .and_then(|v| v.open())
                            .map_err(|_| Error::Changed)?,
                    )
                }
                Err(_) => return Err(Error::Storage),
            };
            let origin = Origin {
                uid: self.source.uid,
                inode: self.source.inode,
                path: path.clone(),
                size: self.source.size,
            };
            let (mut plan, seal) =
                Bootstrap::from_review(origin, proof, |at, out| input.read(at, out)).map_err(
                    |error| match error {
                        SignatureError::Input(error) => error,
                        SignatureError::Rejected(_) => Error::Integrity,
                    },
                )?;
            if plan.package != self.id
                || plan.version_code != self.version
                || plan.loader()?.files != self.files
                || plan.verified != self.verified
            {
                return Err(Error::Changed);
            }
            let mut file = ProbeFile::new(input, seal, None)?;
            if let Some(receipt) = &self.receipt {
                file.register(receipt.clone())?;
            }
            plan.attach.as_mut().ok_or(Error::Storage)?.file = Some(file);
            #[cfg(all(feature = "startup-probe-usb", target_os = "uefi"))]
            usb::require_pinned(&plan).map_err(|_| Error::Changed)?;
            self.linked = Some(Box::new(plan));
        }
        self.linked.as_deref_mut().ok_or(Error::Changed)
    }

    /// Apply exactly one interactive decision. Installation never enters
    /// executable code. The terminal command, scripts and share actions are
    /// independent. Opening reports the real boundary before any Activity.
    pub fn apply(
        &mut self,
        fs: &mut MemoryVolume,
        action: StreamAction,
    ) -> Result<Option<StreamStop>> {
        self.check(fs)?;
        let uid = self.source.uid;
        match (action, self.registered()) {
            (StreamAction::Install, false) => {
                room(fs, &self.id, entries(fs)?.0.len())?;
                let plan = self.link(fs)?;
                record::publish(fs, uid, plan)?;
                Ok(None)
            }
            (StreamAction::Open, true) => {
                let plan = self.link(fs)?;
                record::current(fs, uid, plan)?;
                crate::activity::prologue::open_source(plan).map(Some)
            }
            (StreamAction::Remove, true) => {
                record::remove(fs, uid, &self.id)?;
                Ok(None)
            }
            _ => Err(Error::Changed),
        }
    }
}

// References share the existing per-profile entry limit with small
// installations. A malformed entry cannot redirect selection or deletion.
fn reference_ids(fs: &MemoryVolume) -> Result<Vec<String>> {
    match fs.desktop_owned(DIRECTORY, AccessRequest::EXECUTE) {
        Err(FsError::NotFound) => return Ok(Vec::new()),
        Ok(meta) if meta.is_directory() => (),
        _ => return Err(Error::Storage),
    }
    owned(fs, DIRECTORY, AccessRequest::READ)?;
    let mut ids = Vec::new();
    for entry in fs.list_path(DIRECTORY).map_err(|_| Error::Storage)?.entries {
        if let Some(id) = entry.name.strip_suffix(".ref").filter(|id| valid_id(id)) {
            if ids.len() >= MAX_INSTALLED {
                return Err(Error::Limit);
            }
            ids.push(String::from(id));
        }
    }
    Ok(ids)
}

pub(in crate::storage) fn room(fs: &MemoryVolume, id: &str, installed: usize) -> Result<()> {
    let references = reference_ids(fs)?;
    if references.iter().any(|item| item == id) {
        return Err(Error::Changed);
    }
    if references.len() + installed >= MAX_INSTALLED {
        return Err(Error::Limit);
    }
    Ok(())
}

/// User-owned APK paths for the interactive package catalog. References
/// convey no identity or permission to execute. Each selected path still
/// requires the same signed review and confirmation as a file manager open.
pub fn stream_catalog(fs: &mut MemoryVolume) -> Result<Vec<String>> {
    let ids = reference_ids(fs)?;
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let uid = fs
        .desktop_owned(DIRECTORY, AccessRequest::EXECUTE)
        .map_err(|_| Error::Storage)?
        .uid;
    let mut paths = Vec::new();
    for id in ids {
        let name = record::path(&id)?;
        let Ok(bytes) = record::read(fs, uid, &name) else {
            continue;
        };
        let Ok(path) = record::selected(&bytes, uid, &id) else {
            continue;
        };
        if fs.desktop_owned(path, AccessRequest::READ).is_ok_and(|m| {
            m.is_file()
                && m.size_bytes > MAX_APK as u64
                && m.size_bytes <= orbita_zip::MAX_MANIFEST_REPORT as u64
        }) && !paths.iter().any(|item| item == path)
        {
            paths.push(String::from(path));
        }
    }
    Ok(paths)
}
