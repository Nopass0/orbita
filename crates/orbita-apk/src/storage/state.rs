//! Trusted adapter for one profile's bounded, plain-text APK preferences.
//! Names from SharedPreferences never participate in constructing a path.
use super::*;
use crate::activity::preferences::{BYTES, ENTRIES, Scalar, key, plain};

const ROOT: &str = "/home/user/Android/.storage";
const MAGIC: &[u8] = b"ORBPREF\x01";
const LIMIT: usize = BYTES + 96;
type Stamp = (u64, u64);

#[derive(Clone)]
pub(crate) struct Binding {
    id: String,
    fingerprint: [u8; 32],
    profile: (usize, u64),
    package: Stamp,
    saved: Option<Stamp>,
}

impl Binding {
    pub(crate) fn matches(&self, p: &Package) -> bool {
        self.id == p.info().id && Some(self.fingerprint) == p.fingerprint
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

fn read<'a>(fs: &'a MemoryVolume, stamp: Stamp) -> Result<&'a [u8]> {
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

/// Bind a private state snapshot only after the explicit launch decision.
/// The SHA-256 here identifies the entire reviewed APK, not its publisher.
pub fn preferences(fs: &MemoryVolume, p: &Package) -> Result<Preferences> {
    p.installable()?;
    current(fs, p)?;
    let Some(fingerprint) = p.fingerprint else {
        return Ok(Preferences::default());
    };
    let id = &p.info().id;
    let package = installed(fs, id)?;
    let saved = record(fs, &path(id)?)?;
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
    });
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
    let bytes = encode(prefs, b)?;
    fs.create_dir_all(ROOT).map_err(|_| Error::Storage)?;
    require_directory(fs, ROOT)?;
    fs.replace_file_path(&name, &bytes)
        .map_err(|_| Error::Storage)?;
    prefs.binding.as_mut().ok_or(Error::Storage)?.saved = stamp(fs, &name)?;
    prefs.dirty = false;
    Ok(())
}

fn encode(prefs: &Preferences, b: &Binding) -> Result<Vec<u8>> {
    prefs.size()?;
    let mut out = MAGIC.to_vec();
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
    if r.take(MAGIC.len())? != MAGIC || r.name()? != id {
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
    if !r.0.is_empty() {
        return Err(Error::Storage);
    }
    result.size()?;
    Ok(result)
}

#[cfg(test)]
mod tests;
