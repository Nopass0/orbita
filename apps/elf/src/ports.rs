//! Pinned binary ports. Both the network installer and the offline importer
//! must match the same catalog. A partial download is never an executable.
use crate::{download, store::Store};
use sha2::{Digest, Sha256};
mod graphics;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufReader, BufWriter, Read, Seek, Write},
    path::{Path, PathBuf},
};

// The SDK allows sequential write-only descriptors, which need not be
// seekable. Count accepted bytes independently of the allocated file size.
struct Download {
    stream: BufWriter<File>,
    written: u64,
    expected: u64,
}

impl Write for Download {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() as u64 > self.expected - self.written {
            return Err(io::Error::other("oversized artifact"));
        }
        let n = self.stream.write(data)?;
        self.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

const LOCK: &str = include_str!("../ports.lock");
pub(crate) const CACHE: &str = "/home/.ports";
pub const PROGRAMS: &[(&str, &str)] = &[
    ("node", "/usr/bin/node"),
    ("qjs", "/usr/bin/qjs"),
    ("tcc", "/usr/bin/tcc"),
    ("busybox", "/bin/busybox"),
    ("bun", "/package/bin/bun"),
    ("chromium", "/usr/lib/chromium/chromium"),
    ("servo", "/servo/servoshell"),
];

pub fn entry(profile: &str) -> Option<&'static str> {
    PROGRAMS.iter().find(|p| p.0 == profile).map(|p| p.1)
}

#[derive(Clone, Copy)]
struct Artifact {
    id: &'static str,
    groups: &'static str,
    bytes: u64,
    sha: &'static str,
    url: &'static str,
}
fn catalog() -> impl Iterator<Item = Artifact> {
    LOCK.lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|line| {
            let mut c = line.split_whitespace();
            Artifact {
                id: c.next().unwrap(),
                groups: c.next().unwrap(),
                bytes: c.next().unwrap().parse().unwrap(),
                sha: c.next().unwrap(),
                url: c.next().unwrap(),
            }
        })
}
fn packages<'a>(profile: &'a str) -> impl Iterator<Item = Artifact> + 'a {
    catalog().filter(move |p| p.groups.split(',').any(|v| v == profile))
}
impl Artifact {
    fn unpack(self, tree: &mut Store, source: impl Read) -> Result<(), String> {
        let reader = BufReader::with_capacity(65536, source);
        if self.url.ends_with(".deb") {
            crate::debian::unpack(tree, reader)
        } else {
            tree.archive(reader)
        }
        .map_err(|e| format!("{}: {e}", self.id))
    }

    fn file(self) -> PathBuf {
        Path::new(CACHE).join(format!("{}-{}", self.id, &self.sha[..16]))
    }
    fn validate(self, path: &Path) -> io::Result<File> {
        let mut f = File::open(path)?;
        let mut h = Sha256::new();
        let mut buf = vec![0; 64 << 10];
        let mut size = 0;
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            size += n as u64;
            if size > self.bytes {
                return Err(io::Error::other("oversized package"));
            }
            h.update(&buf[..n]);
        }
        if size != self.bytes || format!("{:x}", h.finalize()) != self.sha {
            return Err(io::Error::other("package size or SHA-256 mismatch"));
        }
        f.rewind()?;
        Ok(f)
    }

    fn store(self, download: impl FnOnce(&mut Download) -> io::Result<()>) -> io::Result<()> {
        self.store_at(&self.file(), download)
    }

    fn store_at(
        self,
        dst: &Path,
        download: impl FnOnce(&mut Download) -> io::Result<()>,
    ) -> io::Result<()> {
        let (temp, f) = temporary(dst)?;
        let result = (|| {
            // MemoryVolume owns a contiguous buffer. A single allocation at
            // the verified catalog length avoids repeated doubling and a
            // second large live buffer during the final reallocation.
            if self.bytes >= 1 << 20 {
                f.set_len(self.bytes).map_err(|e| {
                    io::Error::new(e.kind(), format!("allocate {} bytes: {e}", self.bytes))
                })?;
            }
            let mut out = Download {
                stream: BufWriter::with_capacity(65536, f),
                written: 0,
                expected: self.bytes,
            };
            download(&mut out).map_err(|e| io::Error::new(e.kind(), format!("transfer: {e}")))?;
            out.flush()?;
            if out.written != self.bytes {
                return Err(io::Error::other("wrong transferred byte count"));
            }
            drop(out);
            drop(
                self.validate(&temp)
                    .map_err(|e| io::Error::new(e.kind(), format!("verify: {e}")))?,
            );
            fs::rename(&temp, dst).map_err(|e| io::Error::new(e.kind(), format!("publish: {e}")))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }
}
/// A crash can leave an incomplete transfer with the same PID after reboot.
/// Never truncate it or unlink a concurrent transfer.
pub(crate) fn temporary(dst: &Path) -> io::Result<(PathBuf, File)> {
    for attempt in 0..64 {
        let path = dst.with_extension(format!("{}.{attempt}.part", orbita_pid()));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(io::Error::new(
                    e.kind(),
                    format!("create {}: {e}", path.display()),
                ));
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "too many unfinished transfers",
    ))
}

pub(crate) fn orbita_pid() -> u32 {
    #[cfg(target_os = "orbita")]
    {
        orbita_sdk::abi::call(orbita_sdk::abi::nr::PROCESS_ID, 0, 0, 0, 0) as u32
    }
    #[cfg(not(target_os = "orbita"))]
    {
        std::process::id()
    }
}

pub fn list() {
    for &(profile, _) in PROGRAMS {
        let files: Vec<_> = packages(profile).collect();
        let size: u64 = files.iter().map(|p| p.bytes).sum();
        let count = files.iter().filter(|p| p.file().exists()).count();
        println!(
            "{profile}  {} KiB  cached {count}/{}",
            size.div_ceil(1024),
            files.len()
        );
    }
}

pub fn install(profile: &str, from: Option<&Path>) -> Result<(), String> {
    if profile != "tcc-source" {
        entry(profile).ok_or("unknown profile, use elf list")?;
    }
    fs::create_dir_all(CACHE).map_err(|e| format!("{CACHE}: {e}"))?;
    let mut net = None;
    for file in packages(profile) {
        let name = file.id;
        if file.validate(&file.file()).is_ok() {
            println!("elf: verified {name}");
            continue;
        }
        println!("elf: fetching {name} ({} KiB)", file.bytes.div_ceil(1024));
        let result = if let Some(dir) = from {
            let src = dir.join(file.url.rsplit('/').next().unwrap());
            file.store(|out| {
                let mut f = File::open(src)?.take(file.bytes + 1);
                io::copy(&mut f, out).map(|_| ())
            })
        } else {
            if net.is_none() {
                net = Some(download::Client::new().map_err(|e| e.to_string())?)
            }
            file.store(|out| net.as_mut().unwrap().get(file.url, file.bytes, out))
        };
        result.map_err(|e| format!("{name}: {e}"))?;
    }
    println!("elf: {profile} ready");
    Ok(())
}

pub fn load(fs: &mut Store, profile: &str) -> Result<(), String> {
    for p in packages(profile) {
        let file = p
            .validate(&p.file())
            .map_err(|e| format!("{}: {e}, run elf install {profile}", p.id))?;
        p.unpack(fs, file)?;
    }
    finish_root(fs, profile)
}

fn finish_root(tree: &mut Store, profile: &str) -> Result<(), String> {
    if profile == "servo" {
        // Debian uses a merged /usr layout. PT_INTERP has the traditional
        // /lib64 name, with its destination under /usr/lib64.
        for (old, target) in [("/lib64", "/usr/lib64"), ("/lib", "/usr/lib")] {
            tree.links.insert(old.into(), target.into());
        }
    }
    if profile == "servo" {
        graphics::prepare(tree)?;
    }
    if let Some(path) = entry(profile)
        && tree.file(path).is_err()
    {
        return Err(format!("{profile} binary missing after unpack"));
    }
    Ok(())
}

/// Same input and decoder as a normal installation. The temporary test
/// package already holds the compressed files in memory. Consume them as
/// we go, with no second copy in the kernel's persistent filesystem.
pub(super) fn load_fixture(tree: &mut Store, profile: &str) -> Result<(), String> {
    if entry(profile).is_none() {
        return Err("unknown fixture profile".into());
    }
    for p in packages(profile) {
        let key = format!("/archives/{}", p.id);
        let data = tree
            .files
            .remove(&key)
            .ok_or_else(|| format!("missing {key}"))?;
        if data.len() as u64 != p.bytes || format!("{:x}", Sha256::digest(data.as_slice())) != p.sha
        {
            return Err(format!("{}: fixture checksum mismatch", p.id));
        }
        p.unpack(tree, data.as_slice())?;
    }
    finish_root(tree, profile)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_ids_hosts_and_integrity_fields_are_unambiguous() {
        let mut seen = std::collections::BTreeSet::new();
        for p in catalog() {
            assert!(p.bytes > 0 && p.bytes <= 160 << 20 && p.sha.len() == 64);
            assert!(p.sha.bytes().all(|c| c.is_ascii_hexdigit()));
            assert!(download::location(p.url).is_ok());
            assert!(
                p.id.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_+".contains(&c))
            );
            assert!(
                p.groups
                    .split(',')
                    .all(|name| name == "tcc-source" || entry(name).is_some())
            );
            assert!(seen.insert(p.id));
        }
        for &(name, _) in PROGRAMS {
            let crt = if name == "servo" { "deb-libc6" } else { "musl" };
            assert!(packages(name).any(|p| p.id == crt));
        }
        assert_eq!(packages("other").count(), 0);
    }
    #[test]
    fn glibc_interpreter_uses_the_same_merged_usr_tree_as_its_dependencies() {
        let mut fs = Store::new();
        fs.insert("/servo/servoshell", Vec::new());
        fs.links.insert(
            "/usr/lib64/ld-linux-x86-64.so.2".into(),
            "../lib/x86_64-linux-gnu/ld-linux-x86-64.so.2".into(),
        );
        fs.insert(
            "/usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2",
            b"loader".to_vec(),
        );
        finish_root(&mut fs, "servo").unwrap();
        assert_eq!(
            fs.file("/lib64/ld-linux-x86-64.so.2").unwrap().as_slice(),
            b"loader"
        );
        assert!(load_fixture(&mut fs, "not-a-port").is_err());
        fs.insert("/archives/musl", b"incomplete".to_vec());
        assert!(load_fixture(&mut fs, "busybox").is_err());
    }

    #[test]
    fn interrupted_transfer_does_not_get_replaced_or_pad_a_short_download() {
        let dir = std::env::temp_dir().join(format!("orbita-store-{}", orbita_pid()));
        fs::create_dir(&dir).unwrap();
        let dst = dir.join("file");
        let stale = dst.with_extension(format!("{}.0.part", orbita_pid()));
        fs::write(&stale, b"previous").unwrap();
        let a = Artifact {
            bytes: 1 << 20,
            sha: "30e14955ebf1352266dc2ff8067e68104607e750abb9d3b36582b8af909fcb58",
            ..catalog().next().unwrap()
        };
        assert!(a.store_at(&dst, |f| f.write_all(&[0; 4])).is_err());
        assert!(!dst.exists());
        a.store_at(&dst, |f| {
            for _ in 0..16 {
                f.write_all(&[0; 65536])?;
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(fs::read(&stale).unwrap(), b"previous");
        assert!(a.validate(&dst).is_ok());
        fs::remove_file(stale).unwrap();
        fs::remove_file(dst).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn wrong_bytes_never_pass_even_at_correct_length() {
        let temp = std::env::temp_dir().join(format!("orbita-elf-{}-validate", orbita_pid()));
        let a = Artifact {
            bytes: 3,
            sha: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ..catalog().next().unwrap()
        };
        fs::write(&temp, b"abc").unwrap();
        assert!(a.validate(&temp).is_ok());
        for bytes in [b"ab".as_slice(), b"ab0", b"abcd"] {
            fs::write(&temp, bytes).unwrap();
            assert!(a.validate(&temp).is_err());
        }
        fs::remove_file(temp).unwrap();
    }
}
