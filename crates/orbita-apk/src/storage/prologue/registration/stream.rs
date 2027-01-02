//! Interactive, owner-bound installation by reference. The preview already
//! checked every signed byte. Only a separate user decision may expand DEX,
//! publish a record, remove it or enter the native Application event.
use super::*;
use crate::signature::{CheckedPages, PageSeal};
use orbita_fs::FileAccessWatch;
use record::Kind;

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

// Both states are safe to move to another core. Neither state holds a
// volume reference, access to another file, or permission to publish.
enum Pending {
    Pages(Selection, CheckedPages),
    Verified(Selection, Box<Bootstrap>, PageSeal),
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
    receipt: Option<Receipt>,
    pending: Option<Pending>,
    linked: Option<Box<Bootstrap>>,
}

/// Consume the page proof of a complete review, bound to the same login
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
    let receipt = record::reviewed(fs, &source, id, version, files, &verified)?;
    let input = match fs.file_source(path) {
        Ok(handle) => Selection::Deferred(
            fs.watch_file_source(path, &handle)
                .map_err(|_| Error::Changed)?,
        ),
        Err(FsError::Unsupported) => {
            let bytes = crate::storage::version(fs, path, size as u64)?;
            Selection::Resident(
                fs.watch_file_version(path, &bytes)
                    .and_then(|v| v.open())
                    .map_err(|_| Error::Changed)?,
            )
        }
        Err(_) => return Err(Error::Storage),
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
        pending: Some(Pending::Pages(input, pages)),
        linked: None,
    }))
}

impl StreamReview {
    /// A record was either published for this source or checked against it.
    /// The actual operation still rechecks both versions and the owner.
    pub fn registered(&self) -> bool {
        self.receipt.is_some() || self.bound().is_some_and(ProbeFile::registered)
    }

    fn kind(&self) -> Kind {
        if self.receipt.as_ref().is_some_and(Receipt::installed)
            || self.bound().is_some_and(ProbeFile::installed_reference)
        {
            Kind::Installation
        } else {
            Kind::Registration
        }
    }

    /// Revoke a stale card without another pathname lookup or media read.
    pub fn current(&self, path: &str) -> bool {
        self.source.path == path
            && self.watch.check().is_ok()
            && self.receipt.as_ref().is_none_or(|v| v.check().is_ok())
            && (self.pending.is_some() || self.bound().is_some_and(|f| f.check().is_ok()))
    }

    #[cfg(all(test, unix, target_os = "linux"))]
    pub(in crate::storage::prologue) fn linked_for_test(&self) -> &Bootstrap {
        self.linked.as_deref().unwrap()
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
        if self.kind() == Kind::Registration {
            record::available(fs, self.source.uid, &self.id)?;
        }
        Ok(())
    }

    /// Read counts for the original verification and DEX selection. Only
    /// an installed, current card can report them. The resident path has
    /// no deferred source calls during its initial verification.
    #[cfg(any(test, feature = "startup-probe"))]
    pub fn installed_reads(&self) -> Option<&crate::SignedReads> {
        if self.kind() != Kind::Installation || !self.current(&self.source.path) {
            return None;
        }
        Some(&self.linked.as_ref()?.loader().ok()?.reads)
    }

    /// Whether an explicit install or cold open needs to verify DEX first.
    pub fn needs_dex(&self) -> bool {
        matches!(self.pending, Some(Pending::Pages(..)))
    }

    /// Verify a confirmed source on a worker. The operation never enters a
    /// process, grants file access, or publishes anything to the desktop.
    /// Only a subsequent apply on the owning thread may do that.
    pub fn verify_dex(&mut self) -> Result<()> {
        self.verify_dex_until_cancelled(|| false)
    }

    /// Verify the confirmed source while its owner still wants the result.
    /// Cancellation discards the in-progress proof. In particular a blocked
    /// page may return, but the decoder must not ask for another page.
    pub fn verify_dex_until_cancelled(&mut self, cancelled: impl Fn() -> bool) -> Result<()> {
        if !self.current(&self.source.path) {
            return Err(Error::Changed);
        }
        if !self.needs_dex() {
            return Ok(());
        }
        let Some(Pending::Pages(input, proof)) = self.pending.take() else {
            return Err(Error::Changed);
        };
        let path = &self.source.path;
        let origin = Origin {
            uid: self.source.uid,
            inode: self.source.inode,
            path: path.clone(),
            size: self.source.size,
        };
        let mut stopped = false;
        let checked = Bootstrap::from_review(origin, proof, |at, out| {
            if stopped || cancelled() {
                stopped = true;
                return None;
            }
            let n = input.read(at, out);
            stopped = cancelled();
            if stopped { None } else { n }
        });
        if stopped || cancelled() {
            return Err(Error::Changed);
        }
        let (plan, seal) = checked.map_err(|error| match error {
            SignatureError::Input(error) => error,
            SignatureError::Rejected(_) => Error::Integrity,
        })?;
        if plan.package != self.id
            || plan.version_code != self.version
            || plan.loader()?.files != self.files
            || plan.verified != self.verified
        {
            return Err(Error::Changed);
        }
        self.pending = Some(Pending::Verified(input, Box::new(plan), seal));
        if !self.current(&self.source.path) {
            return Err(Error::Changed);
        }
        Ok(())
    }

    fn link(&mut self) -> Result<&mut Bootstrap> {
        if self.needs_dex() {
            self.verify_dex()?;
        }
        if let Some(Pending::Verified(input, mut plan, seal)) = self.pending.take() {
            let mut file = ProbeFile::new(input, seal, None)?;
            if let Some(receipt) = &self.receipt {
                file.register(receipt.clone())?;
            }
            plan.attach.as_mut().ok_or(Error::Storage)?.file = Some(file);
            #[cfg(all(feature = "startup-probe-usb", target_os = "uefi"))]
            usb::require_pinned(&plan).map_err(|_| Error::Changed)?;
            self.linked = Some(plan);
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
        self.apply_with_zone(fs, action, crate::TimeZone::default())
    }

    /// Apply an interactive decision using the current shell clock profile.
    /// Only Open provides a snapshot to the new application process.
    pub fn apply_with_zone(
        &mut self,
        fs: &mut MemoryVolume,
        action: StreamAction,
        zone: crate::TimeZone,
    ) -> Result<Option<StreamStop>> {
        self.check(fs)?;
        let uid = self.source.uid;
        match (action, self.registered()) {
            (StreamAction::Install, false) => {
                room(fs, &self.id, entries(fs)?.0.len())?;
                let plan = self.link()?;
                record::publish(fs, uid, plan, Kind::Installation)?;
                Ok(None)
            }
            (StreamAction::Open, true) => {
                let plan = self.link()?;
                record::current(fs, uid, plan)?;
                crate::activity::prologue::open_source(plan, zone).map(Some)
            }
            (StreamAction::Remove, true) => {
                record::remove(fs, uid, &self.id, self.kind())?;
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
