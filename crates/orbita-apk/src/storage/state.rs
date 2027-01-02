//! Trusted adapter for one profile’s bounded APK preferences and private files.
//! Names from SharedPreferences never participate in constructing a path.
use super::*;
use crate::activity::files::tree::{self, Node};
use crate::activity::preferences::{BYTES, ENTRIES, Scalar, key, plain};

const ROOT: &str = "/home/user/Android/.storage";
const MAGIC: &[u8] = b"ORBPREF\x01";
const FILE_MAGIC: &[u8] = b"ORBPREF\x02";
const LIMIT: usize = BYTES + 96 + tree::MAX_TREE;
type Stamp = (u64, u64);

#[derive(Clone)]
pub(crate) struct Binding {
    id: String,
    fingerprint: [u8; 32],
    profile: (usize, u64),
    package: Stamp,
    saved: Option<Stamp>,
    source: Option<orbita_fs::FileVersionWatch>,
    installation: orbita_fs::FileAccessWatch,
    record: Option<orbita_fs::FileAccessWatch>,
}

impl Binding {
    // The decoded tree can outlive its backing file. No read of private
    // state may survive a policy, package, record or login change.
    pub(crate) fn check_private(&self) -> Result<()> {
        self.installation.check().map_err(|_| Error::Changed)?;
        if let Some(record) = &self.record {
            record.check().map_err(|_| Error::Changed)?;
        }
        Ok(())
    }

    pub(crate) fn open_source(&self) -> Result<orbita_fs::FileVersionView> {
        self.source
            .as_ref()
            .ok_or(Error::Storage)?
            .open()
            .map_err(|_| Error::Changed)
    }

    pub(crate) fn matches(&self, p: &Package) -> bool {
        self.id == p.info().id
            && Some(self.fingerprint) == p.fingerprint
            && self.check_private().is_ok()
    }
}

fn path(id: &str) -> Result<String> {
    if !valid_id(id) {
        return Err(Error::Storage);
    }
    Ok(format!("{ROOT}/{id}.prs"))
}

fn stamp(fs: &MemoryVolume, path: &str) -> Result<Option<Stamp>> {
    match fs.metadata_single_file(path) {
        Ok(meta) => Ok(Some((meta.inode.0, meta.generation))),
        Err(FsError::NotFound) => Ok(None),
        Err(_) => Err(Error::Storage),
    }
}

fn installed(fs: &MemoryVolume, id: &str) -> Result<Stamp> {
    for dir in ["/home", "/home/user", DIRECTORY] {
        require_directory(fs, dir)?;
    }
    stamp(fs, &installed_path(id).ok_or(Error::Storage)?)?.ok_or(Error::Changed)
}

// Call after checking the path through DIRECTORY. Never descend into
// .storage when that entry is a link or any other non-directory.
fn record(fs: &MemoryVolume, name: &str) -> Result<Option<Stamp>> {
    match fs.stat_path_nofollow(ROOT) {
        Ok(meta) if meta.is_directory() => stamp(fs, name),
        Err(FsError::NotFound) => Ok(None),
        _ => Err(Error::Storage),
    }
}

fn read(fs: &MemoryVolume, stamp: Stamp) -> Result<&[u8]> {
    let bytes = fs
        .regular_file_range(orbita_fs::InodeId(stamp.0), 0, LIMIT + 1)
        .map_err(|_| Error::Storage)?;
    if bytes.len() > LIMIT {
        return Err(Error::Limit);
    }
    Ok(bytes)
}

// Refuse to remove an unrelated file as a side effect of package changes.
pub(super) fn prior(fs: &MemoryVolume, id: &str) -> Result<Option<String>> {
    let name = path(id)?;
    let Some(saved) = record(fs, &name)? else {
        return Ok(None);
    };
    owned(fs, ROOT, AccessRequest::CREATE)?;
    owned(fs, &name, AccessRequest::READ)?;
    decode(read(fs, saved)?, id, None)?;
    Ok(Some(name))
}

// Keep user data only on an exact same-certificate upgrade. Do not
// overwrite a stale or unrelated record, even if it has the right name.
pub(super) fn migration(
    fs: &MemoryVolume,
    id: &str,
    previous: Option<[u8; 32]>,
    next: Option<[u8; 32]>,
) -> Result<Option<(String, Arc<Vec<u8>>)>> {
    let name = path(id)?;
    let Some(saved) = record(fs, &name)? else {
        return Ok(None);
    };
    let (Some(previous), Some(next)) = (previous, next) else {
        return Err(Error::Changed);
    };
    owned(fs, &name, AccessRequest::READ_WRITE)?;
    let raw = read(fs, saved)?;
    decode(raw, id, Some(previous))?;
    let offset = MAGIC.len() + 1 + id.len();
    let mut bytes = raw.to_vec();
    bytes
        .get_mut(offset..offset + next.len())
        .ok_or(Error::Storage)?
        .copy_from_slice(&next);
    Ok(Some((name, Arc::new(bytes))))
}

// A separate registration gets no access to existing private records.
#[cfg(any(test, feature = "stream-launch"))]
pub(super) fn probe_vacant(fs: &MemoryVolume, id: &str) -> Result<bool> {
    Ok(record(fs, &path(id)?)?.is_none())
}

// The diagnostic keeps only a weak revocation check. The ordinary
// installer still owns all private data and the only writer. Observe the
// closest vacant child on a first launch, even before .storage exists.
#[cfg(any(test, feature = "stream-launch"))]
#[cfg(any(
    test,
    all(
        feature = "startup-probe",
        any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))
    )
))]
pub(super) fn checked_probe_source(
    fs: &MemoryVolume,
    id: &str,
    digest: [u8; 32],
) -> Result<orbita_fs::FileAccessWatch> {
    installed(fs, id)?;
    checked_private(fs, id, digest)
}

// Both installation formats observe this exact private state version.
// A registration alone is never allowed to request it.
#[cfg(any(test, feature = "stream-launch"))]
pub(super) fn checked_private(
    fs: &MemoryVolume,
    id: &str,
    digest: [u8; 32],
) -> Result<orbita_fs::FileAccessWatch> {
    owned(fs, DIRECTORY, AccessRequest::EXECUTE)?;
    let name = path(id)?;
    if let Some(saved) = record(fs, &name)? {
        owned(fs, ROOT, AccessRequest::EXECUTE)?;
        let watch = fs.watch_desktop_read(&name).map_err(|_| Error::Storage)?;
        decode(read(fs, saved)?, id, Some(digest))?;
        watch.check().map_err(|_| Error::Changed)?;
        return Ok(watch);
    }
    let vacant = match fs.stat_path_nofollow(ROOT) {
        Ok(dir) if dir.is_directory() => name.as_str(),
        Err(FsError::NotFound) => ROOT,
        _ => return Err(Error::Storage),
    };
    fs.watch_desktop_absence(vacant).map_err(|_| Error::Storage)
}

// Keep no decoded values or private file buffers in a cached stream plan.
// A weak version can be upgraded only while the corresponding receipt,
// signed APK, profile, private permissions and exact bytes are still live.
#[cfg(feature = "stream-launch")]
#[derive(Clone)]
pub(super) struct SettingsSource {
    id: String,
    digest: [u8; 32],
    saved: Option<orbita_fs::FileVersionWatch>,
}

#[cfg(feature = "stream-launch")]
impl SettingsSource {
    pub(super) fn checked(
        fs: &MemoryVolume,
        id: &str,
        digest: [u8; 32],
        access: &orbita_fs::FileAccessWatch,
    ) -> Result<Self> {
        access.check().map_err(|_| Error::Changed)?;
        let name = path(id)?;
        let saved = if let Some(stamp) = record(fs, &name)? {
            // checked_private already checked access and decoded the bounded
            // version. A second path or a replacement must never be used.
            owned(fs, ROOT, AccessRequest::EXECUTE)?;
            owned(fs, &name, AccessRequest::READ)?;
            let bytes = fs.file_version(&name).map_err(|_| Error::Changed)?;
            if !core::ptr::eq(bytes.as_slice(), read(fs, stamp)?) {
                return Err(Error::Changed);
            }
            Some(
                fs.watch_file_version(&name, &bytes)
                    .map_err(|_| Error::Changed)?,
            )
        } else {
            None
        };
        access.check().map_err(|_| Error::Changed)?;
        Ok(Self {
            id: id.into(),
            digest,
            saved,
        })
    }
    pub(super) fn store(
        &self,
        id: &str,
        digest: &[u8; 32],
        name: &str,
    ) -> Result<alloc::collections::BTreeMap<String, Scalar>> {
        if self.id != id || &self.digest != digest {
            return Err(Error::Changed);
        }
        if !key(name) {
            return Err(Error::Storage);
        }
        let Some(saved) = &self.saved else {
            // The caller holds the live OrbitaFS absence watch.
            return Ok(Default::default());
        };
        let snapshot = saved.open().map_err(|_| Error::Changed)?;
        let values = snapshot
            .with_bytes(|raw| decode(raw, id, Some(*digest)))
            .map_err(|_| Error::Changed)??;
        Ok(values
            .data
            .into_iter()
            .filter_map(|((store, key), value)| (name == store).then_some((key, value)))
            .collect())
    }
}

/// Bind a private state snapshot only after the explicit launch decision.
/// The SHA-256 here identifies the entire reviewed APK, not its publisher.
pub fn preferences(fs: &MemoryVolume, p: &Package) -> Result<Preferences> {
    p.installable()?;
    let id = &p.info().id;
    let apk = installed_path(id).ok_or(Error::Storage)?;
    let installation = fs.watch_desktop_read(&apk).map_err(|_| Error::Storage)?;
    // A source reader must refer to the installed verification buffer.
    // Reject a replaced or cold file before current() could load it.
    let source = if p.program.as_ref().is_ok_and(|program| program.reads_source) {
        Some(
            fs.watch_file_version(&apk, &p.bytes)
                .map_err(|_| Error::Changed)?,
        )
    } else {
        None
    };
    current(fs, p)?;
    let Some(fingerprint) = p.fingerprint else {
        return Ok(Preferences::default());
    };
    let package = installed(fs, id)?;
    let name = path(id)?;
    let saved = record(fs, &name)?;
    let record = saved
        .map(|_| fs.watch_desktop_read(&name).map_err(|_| Error::Storage))
        .transpose()?;
    let mut prefs = if let Some(file) = saved {
        decode(read(fs, file)?, id, Some(fingerprint))?
    } else {
        Preferences::default()
    };
    prefs.binding = Some(Binding {
        id: id.clone(),
        fingerprint,
        profile: fs.desktop_epoch(),
        package,
        saved,
        source,
        installation,
        record,
    });
    prefs.check_private()?;
    Ok(prefs)
}

/// Commit one completed event to the RAM volume. Recheck the login epoch
/// and both inode generations. A stale activity cannot write a replacement
/// package's preferences or clobber a newer event from another window.
pub fn save_preferences(fs: &mut MemoryVolume, activity: &mut Activity) -> Result<()> {
    if !activity.needs_save() {
        return Ok(());
    }
    let prefs = activity.private_values();
    let b = prefs.binding.as_ref().ok_or(Error::Storage)?;
    let name = path(&b.id)?;
    if b.profile != fs.desktop_epoch()
        || b.package != installed(fs, &b.id)?
        || b.saved != record(fs, &name)?
    {
        return Err(Error::Changed);
    }
    b.check_private()?;
    let bytes = Arc::new(encode(prefs, b)?);
    if b.saved.is_some() {
        owned(fs, &name, AccessRequest::READ_WRITE)?;
        fs.install_version(&name, bytes)
            .map_err(|_| Error::Storage)?;
    } else {
        private_directory(fs, ROOT)?
            .create_private_version(&name, bytes)
            .map_err(|_| Error::Storage)?;
    }
    // Rebind only this successful writer. Other windows keep their
    // invalidated observation and cannot read the superseded record.
    let b = prefs.binding.as_mut().ok_or(Error::Storage)?;
    b.saved = stamp(fs, &name)?;
    b.record = Some(fs.watch_desktop_read(&name).map_err(|_| Error::Storage)?);
    prefs.dirty = false;
    Ok(())
}

fn encode(prefs: &Preferences, b: &Binding) -> Result<Vec<u8>> {
    prefs.size()?;
    let has_files = !prefs.files.is_empty();
    let mut out = if has_files { FILE_MAGIC } else { MAGIC }.to_vec();
    out.push(b.id.len() as u8);
    out.extend_from_slice(b.id.as_bytes());
    out.extend_from_slice(&b.fingerprint);
    out.push(prefs.data.len() as u8);
    for ((store, k), v) in &prefs.data {
        for name in [store, k] {
            out.push(name.len() as u8);
            out.extend_from_slice(name.as_bytes());
        }
        match v {
            Scalar::Integer(n) => {
                out.push(0);
                out.extend_from_slice(&n.to_le_bytes());
            }
            Scalar::Flag(x) => out.extend_from_slice(&[1, u8::from(*x)]),
            Scalar::Text(t) => {
                out.push(2);
                out.extend_from_slice(&(t.len() as u16).to_le_bytes());
                out.extend_from_slice(t.as_bytes());
            }
        }
    }
    if has_files {
        out.reserve(tree::size(&prefs.files)?);
        out.push(prefs.files.len() as u8);
        for (path, node) in &prefs.files {
            out.push(path.len() as u8);
            out.extend_from_slice(path.as_bytes());
            match node {
                Node::Directory => out.push(0),
                Node::File(bytes) => {
                    out.push(1);
                    out.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
                    out.extend_from_slice(bytes);
                }
            }
        }
    }
    if out.len() > LIMIT {
        return Err(Error::Limit);
    }
    Ok(out)
}

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (data, rest) = self.0.split_at_checked(n).ok_or(Error::Storage)?;
        self.0 = rest;
        Ok(data)
    }
    fn short(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn utf(&mut self, n: usize) -> Result<&'a str> {
        core::str::from_utf8(self.take(n)?).map_err(|_| Error::Storage)
    }
    fn name(&mut self) -> Result<String> {
        let n = usize::from(self.short()?);
        let text = self.utf(n)?;
        if !key(text) {
            return Err(Error::Storage);
        }
        Ok(String::from(text))
    }
}

fn decode(raw: &[u8], id: &str, expected: Option<[u8; 32]>) -> Result<Preferences> {
    let mut r = Reader(raw);
    if raw.len() > LIMIT {
        return Err(Error::Limit);
    }
    let magic = r.take(MAGIC.len())?;
    if (magic != MAGIC && magic != FILE_MAGIC) || r.name()? != id {
        return Err(Error::Storage);
    }
    let bytes = r.take(32)?;
    if expected.is_some_and(|hash| hash != bytes) {
        return Err(Error::Changed);
    }
    let n = usize::from(r.short()?);
    if n > ENTRIES {
        return Err(Error::Limit);
    }
    let mut result = Preferences::default();
    for _ in 0..n {
        let name = (r.name()?, r.name()?);
        let value = match r.short()? {
            0 => Scalar::Integer(i32::from_le_bytes(
                r.take(4)?.try_into().map_err(|_| Error::Storage)?,
            )),
            1 => Scalar::Flag(match r.short()? {
                0 => false,
                1 => true,
                _ => return Err(Error::Storage),
            }),
            2 => {
                let n = u16::from_le_bytes(r.take(2)?.try_into().map_err(|_| Error::Storage)?);
                let t = r.utf(usize::from(n))?;
                if !plain(t) {
                    return Err(Error::Storage);
                }
                Scalar::Text(String::from(t))
            }
            _ => return Err(Error::Storage),
        };
        if result.data.insert(name, value).is_some() {
            return Err(Error::Storage);
        }
    }
    if magic == FILE_MAGIC {
        let count = usize::from(r.short()?);
        if !(1..=tree::MAX_NODES).contains(&count) {
            return Err(Error::Storage);
        }
        for _ in 0..count {
            let n = usize::from(r.short()?);
            let name = r.utf(n)?;
            if !tree::valid(name) {
                return Err(Error::Storage);
            }
            let node = match r.short()? {
                0 => Node::Directory,
                1 => {
                    let len = usize::from(u16::from_le_bytes(
                        r.take(2)?.try_into().map_err(|_| Error::Storage)?,
                    ));
                    if len > tree::MAX_FILE {
                        return Err(Error::Limit);
                    }
                    Node::File(Arc::new(r.take(len)?.to_vec()))
                }
                _ => return Err(Error::Storage),
            };
            if result.files.insert(String::from(name), node).is_some() {
                return Err(Error::Storage);
            }
        }
        tree::size(&result.files)?;
    }
    if !r.0.is_empty() {
        return Err(Error::Storage);
    }
    result.size()?;
    Ok(result)
}

#[cfg(test)]
mod tests;
