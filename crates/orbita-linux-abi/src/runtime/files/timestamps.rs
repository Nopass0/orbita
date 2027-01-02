//! Time operations on private entries and live Orbita desktop inodes.
//! Untouched extracted inputs share the epoch. Only guest modifications need
//! an entry, so installing a source archive does not require one clock read
//! or one extra path allocation per header.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use super::{CWD, Machine, Result};
use crate::time::{SystemTime, UNIX_EPOCH};

const NOFOLLOW: u64 = 0x100;
const EMPTY_PATH: u64 = 0x1000;
const NOW: u64 = (1 << 30) - 1;
const OMIT: u64 = NOW - 1;

pub(super) fn now() -> [u64; 2] {
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    [t.as_secs(), t.subsec_nanos().into()]
}

// Preserve the unsigned syscall register until the final signed time
// conversion. Explicit values are checked before any inode is touched.
fn native_pair(pair: [Option<[u64; 2]>; 2], touch: bool) -> Result<Option<[Option<i64>; 2]>> {
    if touch {
        return Ok(None);
    }
    let mut result = [None; 2];
    for (to, from) in result.iter_mut().zip(pair) {
        if let Some([s, ns]) = from {
            *to = Some(orbita_fs::FileTimes::compose(s as i64, ns).ok_or(75)?);
        }
    }
    Ok(Some(result))
}

impl Machine<'_> {
    pub(in crate::runtime) fn changed(&mut self, key: &str, created: bool) {
        if self.desktop_path(key) {
            if created {
                self.changes.created(key, self.is_directory(key));
            } else {
                self.changes.modified(key);
            }
            return;
        }
        if created {
            self.changes.created(key, self.fs.dirs.contains(key));
        } else {
            self.fs.refresh_names(key);
            self.changes.modified(key);
        }
        let t = now();
        if let Some(times) = self.fs.times.get_mut(key) {
            if created {
                times[0] = t;
            }
            times[1] = t;
            times[2] = t;
        } else {
            self.fs
                .times
                .insert(key.into(), [if created { t } else { [0, 0] }, t, t]);
        }
    }

    // utime, utimes, futimesat, utimensat. The null path form targets
    // an open fd (used by musl futimens), including an unlinked file.
    pub(super) fn set_times(&mut self, nr: u64, a: u64, b: u64, c: u64, d: u64) -> Result<u64> {
        let (dir, path, src, flags) = match nr {
            132 | 235 => (CWD, a, b, 0),
            261 => (a as i32, b, c, 0),
            280 => (a as i32, b, c, d as u32 as u64),
            _ => return Err(38),
        };
        if flags & !(NOFOLLOW | EMPTY_PATH) != 0 {
            return Err(22);
        }
        let t = now();
        let mut pair = [Some(t); 2];
        let mut touch = true;
        if src != 0 {
            let stride = if nr == 132 { 8 } else { 16 };
            self.vm.readable(src, 2 * stride)?;
            for (i, dst) in pair.iter_mut().enumerate() {
                let ptr = src + (i * stride) as u64;
                let seconds = self.vm.word(ptr)?;
                let ns = match nr {
                    132 => 0,
                    235 | 261 => {
                        let us = self.vm.word(ptr + 8)?;
                        if us >= 1_000_000 {
                            return Err(22);
                        }
                        us * 1_000
                    }
                    _ => self.vm.word(ptr + 8)?,
                };
                touch &= ns == NOW;
                *dst = match ns {
                    NOW => Some(t),
                    OMIT => None,
                    0..1_000_000_000 => Some([seconds, ns]),
                    _ => return Err(22),
                };
            }
            if pair == [None, None] {
                return Ok(0);
            }
        }
        let name = if path == 0 {
            if nr == 132 || nr == 235 || dir == CWD {
                return Err(14);
            }
            if flags & NOFOLLOW != 0 {
                return Err(22);
            }
            if self.fd(dir)?.status() & 0x20_0000 != 0 {
                return Err(9);
            }
            String::new()
        } else {
            let name = self.vm.string(path)?;
            if name.is_empty() && flags & EMPTY_PATH == 0 {
                return Err(2);
            }
            name
        };
        if name.is_empty() && dir != CWD && let Some(file) = self.fd(dir)?.desktop.clone() {
            let desc = self.fd(dir)?;
            let key = (!file.is_deleted()).then(|| desc.current_path().into_owned());
            let request = native_pair(pair, touch)?;
            let now = orbita_fs::FileTimes::compose(t[0] as i64, t[1]).ok_or(75)?;
            let home = self.desktop_files.as_mut().ok_or(9)?;
            if !touch && file.stat(home).map_err(super::desktop::errno)?.uid != home.login_uid() {
                return Err(1);
            }
            file.set_times(home, now, request).map_err(super::desktop::errno)?;
            if let Some(key) = key {
                self.changes.attributes(&key, file.handle().is_directory());
            }
            return Ok(0);
        }
        let key = if name.is_empty() && dir == CWD {
            self.cwd.clone()
        } else {
            self.key(dir, &name)?
        };
        let key = if name.is_empty() && self.held_link(dir, &key) {
            key
        } else if flags & NOFOLLOW != 0 {
            self.unfollowed(&key)?
        } else {
            self.resolve_file(&key)?
        };
        if self.desktop_path(&key) {
            let request = native_pair(pair, touch)?;
            let now = orbita_fs::FileTimes::compose(t[0] as i64, t[1]).ok_or(75)?;
            let home = self.desktop_files.as_mut().ok_or(2)?;
            let file = home.open(&key, orbita_fs::AccessRequest::NONE, None, false, false, false)
                .map_err(super::desktop::errno)?;
            if !touch && home.stat(file).map_err(super::desktop::errno)?.uid != home.login_uid() {
                return Err(1);
            }
            home.set_times(file, now, request).map_err(super::desktop::errno)?;
            self.changes.attributes(&key, file.is_directory());
            return Ok(0);
        }
        if !self.fs.has_file(&key)
            && !self.fs.dirs.contains(&key)
            && !self.fs.links.contains_key(&key)
        {
            return Err(2);
        }
        let key = self.fs.hardlinks.get(&key).cloned().unwrap_or(key);
        if self.fs.immutable_path(&key) {
            return Err(1);
        }
        let times = self.fs.times.entry(key).or_default();
        for (i, value) in pair.into_iter().enumerate() {
            if let Some(v) = value {
                times[i] = v;
            }
        }
        times[2] = t;
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    #[test]
    fn touch_sets_nanoseconds_follows_links_and_preserves_times_during_rename() {
        let mut tree = Store::new();
        tree.insert("/home/obj", vec![]);
        tree.links.insert("/home/link".into(), "obj".into());
        let mut m = Machine::new(&mut tree, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/home/link\0").unwrap();
        m.vm.write(p + 32, b"/home/obj\0").unwrap();
        m.vm.write(p + 48, b"/home/lib\0").unwrap();
        let stamp = p + 64;
        let stat = p + 128;
        for (i, n) in [7, 42, 9, 87].into_iter().enumerate() {
            m.vm.put(stamp + (8 * i) as u64, n).unwrap();
        }
        m.files(280, [CWD as u64, p, stamp, 0, 0, 0]).unwrap();
        assert_eq!(m.fs.times["/home/obj"][1], [9, 87]);
        assert!(!m.fs.times.contains_key("/home/link"));
        m.files(280, [CWD as u64, p, stamp, NOFOLLOW, 0, 0])
            .unwrap();
        assert_eq!(m.fs.times["/home/link"][0], [7, 42]);
        let fd = m.files(2, [p, 2, 0, 0, 0, 0]).unwrap();
        m.files(82, [p + 32, p + 48, 0, 0, 0, 0]).unwrap();
        assert!(!m.fs.times.contains_key("/home/obj"));
        m.files(5, [fd, stat, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.vm.word(stat + 72).unwrap(), 7);
        assert_eq!(m.vm.word(stat + 80).unwrap(), 42);
        assert_eq!(m.vm.word(stat + 88).unwrap(), 9);
        assert_eq!(m.vm.word(stat + 96).unwrap(), 87);
        m.vm.put(stamp + 8, OMIT).unwrap();
        m.vm.put(stamp + 24, NOW).unwrap();
        m.files(280, [fd, 0, stamp, 0, 0, 0]).unwrap();
        assert_eq!(m.fs.times["/home/lib"][0], [7, 42]);
        assert_ne!(m.fs.times["/home/lib"][1], [9, 87]);
        m.files(87, [p + 48, 0, 0, 0, 0, 0]).unwrap();
        assert!(!m.fs.times.contains_key("/home/lib"));
        m.files(280, [fd, 0, 0, 0, 0, 0]).unwrap();
        m.files(5, [fd, stat, 0, 0, 0, 0]).unwrap();
        assert!(m.vm.word(stat + 88).unwrap() > 0);
    }

    #[test]
    fn timestamps_reject_partial_changes_and_track_write_and_truncate() {
        let mut tree = Store::new();
        let mut m = Machine::new(&mut tree, false);
        let p = m.vm.allocate(4096, 4096, 3).unwrap();
        m.vm.write(p, b"/tmp/stamp\0").unwrap();
        let stamp = p + 32;
        let args = [CWD as u64, p, stamp, 0, 0, 0];
        assert_eq!(m.files(280, args), Err(2));
        let fd = m.files(2, [p, 66, 0o600, 0, 0, 0]).unwrap();
        assert!(m.fs.times["/tmp/stamp"][1][0] > 0);
        m.vm.put(stamp + 8, 123).unwrap();
        m.vm.put(stamp + 24, 321).unwrap();
        m.files(235, [p, stamp, 0, 0, 0, 0]).unwrap();
        let old = m.fs.times["/tmp/stamp"];
        assert_eq!(old[1], [0, 321000]);
        m.vm.put(stamp + 24, 1_000_000_000).unwrap();
        assert_eq!(m.files(280, args), Err(22));
        assert_eq!(m.files(280, [fd, 0, p + 4088, 0, 0, 0]), Err(14));
        assert_eq!(m.files(280, [fd, 0, 0, 4, 0, 0]), Err(22));
        assert_eq!(m.fs.times["/tmp/stamp"], old);
        m.files(1, [fd, p, 1, 0, 0, 0]).unwrap();
        assert!(m.fs.times["/tmp/stamp"][1][0] > 0);
        m.files(132, [p, stamp, 0, 0, 0, 0]).unwrap();
        assert_eq!(m.fs.times["/tmp/stamp"][1], [123, 0]);
        m.files(77, [fd, 0, 0, 0, 0, 0]).unwrap();
        assert!(m.fs.times["/tmp/stamp"][1][0] > 0);
    }
}
