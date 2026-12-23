//! Guest filesystem overlay. Archives are read only into the process's
//! memory. No archive entry is ever unpacked into the Orbita system tree.
use crate::memory::Result;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    rc::Rc,
};

const MAX_EXPANDED: u64 = 768 << 20;
const MAX_ENTRIES: usize = 65536;
pub type Bytes = Rc<Vec<u8>>;

pub fn path(base: &str, name: &str) -> Result<String> {
    if name.is_empty() {
        return Err(2);
    }
    if name.len() > 4096 || name.contains('\0') {
        return Err(36);
    }
    let mut parts = Vec::new();
    let base = if name.starts_with('/') { "" } else { base };
    for s in base.split('/').chain(name.split('/')) {
        match s {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(s),
        }
    }
    let result = format!("/{}", parts.join("/"));
    if result.len() > 4096 {
        return Err(36);
    }
    Ok(result)
}
pub fn parent(p: &str) -> &str {
    p.rsplit_once('/')
        .map(|v| v.0)
        .filter(|s| !s.is_empty())
        .unwrap_or("/")
}

#[derive(Clone, Default)]
pub struct Store {
    pub files: BTreeMap<String, Bytes>,
    pub links: BTreeMap<String, String>,
    pub dirs: BTreeSet<String>,
    // Explicit owner/group/other permission bits for the private overlay.
    // Never import privilege bits from an archive or change the host mode.
    pub(crate) modes: BTreeMap<String, u64>,
    // Sparse Linux stat timespec pairs for atime, mtime and ctime.
    pub(crate) times: BTreeMap<String, [[u64; 2]; 3]>,
}
impl Store {
    pub fn new() -> Self {
        let mut s = Self::default();
        for dir in [
            "/",
            "/tmp",
            "/dev",
            "/dev/shm",
            "/home",
            "/etc",
            "/bin",
            "/usr/bin",
            "/lib",
            "/usr/lib",
            "/proc/self/fd",
            "/sys",
            "/orbita",
        ] {
            s.mkdir_all(dir)
        }
        s.insert("/etc/hosts", b"127.0.0.1 localhost orbita\n".to_vec());
        s.insert(
            "/etc/passwd",
            b"orbita:x:1000:1000:Orbita:/home:/bin/sh\n".to_vec(),
        );
        s.insert("/etc/group", b"orbita:x:1000:\n".to_vec());
        s
    }
    pub fn mkdir_all(&mut self, mut dir: &str) {
        while self.dirs.insert(dir.into()) && dir != "/" {
            dir = parent(dir)
        }
    }
    pub fn insert(&mut self, key: &str, data: Vec<u8>) {
        self.mkdir_all(parent(key));
        self.links.remove(key);
        if !self.files.contains_key(key) {
            self.times.remove(key);
        }
        self.files.insert(key.into(), Rc::new(data));
    }
    pub fn resolve(&self, key: &str) -> Result<String> {
        let mut key = key.to_owned();
        for _ in 0..40 {
            let mut next = None;
            for end in key
                .match_indices('/')
                .map(|p| p.0)
                .skip(1)
                .chain(std::iter::once(key.len()))
            {
                let prefix = &key[..end];
                if let Some(link) = self.links.get(prefix) {
                    let dest = path(parent(prefix), link)?;
                    next = Some(path("/", &format!("{}{}", dest, &key[end..]))?);
                    break;
                }
            }
            if let Some(p) = next {
                key = p
            } else {
                return Ok(key);
            }
        }
        Err(40)
    }
    // Virtual executable names backed by Orbita's command interpreter.
    // A real file, directory or symbolic link always takes precedence.
    pub(crate) fn command<'a>(&self, key: &'a str) -> Option<&'a str> {
        let name = key.strip_prefix("/bin/").or_else(|| key.strip_prefix("/usr/bin/"))?;
        if !matches!(name, "sh" | "env" | "echo" | "printf" | "true" | "false" | "test"
            | "pwd" | "dirname" | "basename" | "mkdir" | "touch" | "rm" | "cp" | "cat" | "uname")
            || self.files.contains_key(key) || self.dirs.contains(key) || self.links.contains_key(key)
        {
            return None;
        }
        Some(name)
    }

    pub fn file(&self, key: &str) -> Result<Bytes> {
        let key = self.resolve(key)?;
        self.files
            .get(&key)
            .cloned()
            .ok_or(if self.dirs.contains(&key) { 21 } else { 2 })
    }
    pub fn archive(&mut self, input: impl Read) -> std::result::Result<(), String> {
        let decoder = flate2::read::MultiGzDecoder::new(input);
        self.tar(decoder)
    }

    pub(super) fn tar(&mut self, input: impl Read) -> std::result::Result<(), String> {
        fn field(bytes: &[u8]) -> std::result::Result<&str, String> {
            std::str::from_utf8(bytes.split(|&c| c == 0).next().unwrap())
                .map_err(|_| "archive name is not UTF-8".into())
        }
        fn number(bytes: &[u8]) -> std::result::Result<u64, String> {
            u64::from_str_radix(field(bytes)?.trim(), 8)
                .map_err(|_| "invalid tar size or checksum".into())
        }
        fn read(r: &mut impl Read, out: &mut [u8]) -> std::result::Result<(), String> {
            r.read_exact(out).map_err(|e| format!("short archive: {e}"))
        }
        let mut input = input.take(MAX_EXPANDED + 1);
        let mut entries = 0;
        let mut hdr = [0u8; 512];
        let mut long_name = None;
        let mut long_link = None;
        loop {
            if input.read(&mut hdr[..1]).map_err(|e| e.to_string())? == 0 {
                break;
            }
            read(&mut input, &mut hdr[1..])?;
            if hdr.iter().all(|&b| b == 0) {
                continue;
            }
            entries += 1;
            if entries > MAX_ENTRIES {
                return Err("archive entry limit".into());
            }
            let sum = hdr
                .iter()
                .enumerate()
                .map(|(i, &n)| {
                    if (148..156).contains(&i) {
                        32
                    } else {
                        u64::from(n)
                    }
                })
                .sum::<u64>();
            if sum != number(&hdr[148..156])? {
                return Err("bad tar checksum".into());
            }
            let size = number(&hdr[124..136])?;
            if size > input.limit() || size > 512 << 20 {
                return Err("oversized tar entry".into());
            }
            let kind = hdr[156];
            if matches!(kind, b'L' | b'K' | b'x' | b'g') && size > 65536 {
                return Err("oversized tar metadata".into());
            }
            let mut bytes = Vec::new();
            bytes
                .try_reserve_exact(size as usize)
                .map_err(|_| "not enough memory to unpack")?;
            bytes.resize(size as usize, 0);
            read(&mut input, &mut bytes)?;
            let pad = (512 - size as usize % 512) % 512;
            read(&mut input, &mut [0; 512][..pad])?;
            match kind {
                b'L' => {
                    long_name = Some(field(&bytes)?.to_owned());
                    continue;
                }
                b'K' => {
                    long_link = Some(field(&bytes)?.to_owned());
                    continue;
                }
                b'x' | b'g' => {
                    for l in bytes.split(|&c| c == b'\n') {
                        let Some(i) = l.iter().position(|&c| c == b' ') else {
                            continue;
                        };
                        let s = &l[i + 1..];
                        if let Some(v) = s.strip_prefix(b"path=") {
                            long_name = Some(field(v)?.to_owned())
                        }
                        if let Some(v) = s.strip_prefix(b"linkpath=") {
                            long_link = Some(field(v)?.to_owned())
                        }
                    }
                    continue;
                }
                _ => {}
            }
            let mut name = field(&hdr[..100])?.to_string();
            if &hdr[257..263] == b"ustar\0" && hdr[345] != 0 {
                name = format!("{}/{name}", field(&hdr[345..500])?)
            }
            let name = long_name.take().unwrap_or(name);
            let target = long_link
                .take()
                .unwrap_or(field(&hdr[157..257])?.to_string());
            if name.starts_with('/') || name.split('/').any(|s| s == "..") {
                return Err("expected a relative archive path".into());
            }
            let key = path("/", &name).map_err(|_| "invalid archive path")?;
            if key.starts_with("/.SIGN.") || matches!(key.as_str(), "/.PKGINFO" | "/.INSTALL") {
                continue;
            }
            match kind {
                0 | b'0' => self.insert(&key, bytes),
                b'5' => self.mkdir_all(&key),
                b'1' | b'2' => {
                    self.mkdir_all(parent(&key));
                    let target = if kind == b'1' {
                        path("/", &target).map_err(|_| "invalid hard link")?
                    } else {
                        target
                    };
                    self.files.remove(&key);
                    self.links.insert(key, target);
                }
                _ => {}
            }
        }
        if input.limit() == 0 || entries == 0 || long_name.is_some() || long_link.is_some() {
            return Err("incomplete or oversized archive".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn links_at_any_component_stay_in_the_guest_root() {
        let mut s = Store::new();
        s.insert("/lib/file", vec![3]);
        s.links.insert("/usr/lib64".into(), "../../../lib".into());
        assert_eq!(*s.file("/usr/lib64/file").unwrap(), vec![3]);
        s.links.insert("/loop".into(), "/loop".into());
        assert_eq!(s.file("/loop"), Err(40));
        assert_eq!(path("/usr/bin", "../../etc/./group").unwrap(), "/etc/group");
        assert_eq!(path("/usr/bin", "/etc//./group").unwrap(), "/etc/group");
    }
}
