//! Pinned binary ports. Both the network installer and the offline importer
//! must match the same catalog. A partial download is never an executable.
use crate::{download, store::Store};
use sha2::{Digest, Sha256};
mod graphics;
pub(crate) mod icons;
mod ready;
mod servo;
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
    ("bun", "/package/bin/bun"),
    ("chromium", "/usr/lib/chromium/chromium"),
    ("chrome", "/opt/google/chrome/chrome"),
    ("dash", "/usr/bin/dash"),
    ("steam-installer", "/usr/games/steam"),
    ("telegram", "/Telegram/Telegram"),
    ("gdbus", "/usr/bin/gdbus"),
    ("servo", "/servo/servoshell"),
    ("servo-media", "/servo/servoshell"),
    ("zed", "/zed.app/bin/zed"),
    ("gcc", "/usr/bin/gcc"),
    ("g++", "/usr/bin/g++"),
    ("make", "/usr/bin/make"),
    ("ninja", "/usr/bin/ninja"),
    ("python3", "/usr/bin/python3"),
    ("rustc", "/usr/bin/rustc"),
    ("cargo", "/usr/bin/cargo"),
];

pub(super) fn source(profile: &str) -> bool {
    matches!(profile, "node-source" | "zed-source" | "bun-source" | "servo-source")
}

pub(super) fn source_root(profile: &str) -> Result<String, String> {
    let name = match profile {
        "servo-source" => "servo",
        "bun-source" => "bun",
        "zed-source" => "zed",
        _ => return Err(format!("unknown Rust source profile: {profile}")),
    };
    let archive = packages(profile).find(|p| p.id == profile).ok_or("missing source pin")?;
    let rev = archive.url.rsplit('/').next().ok_or("missing source revision")?;
    Ok(format!("/{name}-{rev}"))
}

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
fn packages(profile: &str) -> impl Iterator<Item = Artifact> + '_ {
    // Several executables share one checked dependency closure on disk.
    let profile = match profile {
        "make" | "g++" | "ninja" => "gcc",
        "cargo" => "rustc",
        other => other,
    };
    catalog().filter(move |p| {
        p.groups.split(',').any(|v| v == profile || profile == "servo-media" && v == "servo")
    })
}
impl Artifact {
    fn unpack(self, tree: &mut Store, source: impl Read) -> Result<(), String> {
        let reader = BufReader::with_capacity(65536, source);
        if self.id == "chrome" {
            crate::debian::unpack_chrome(tree, reader)
        } else if self.url.ends_with(".deb") {
            crate::debian::unpack(tree, reader)
        } else if self.url.starts_with("https://codeload.github.com/") {
            let skip = match self.id {
                "bun-source" => "test",
                "servo-source" => "tests",
                "zed-source" => "",
                _ => return Err(format!("unknown source archive: {}", self.id)),
            };
            tree.sources(reader, source_root(self.id)?.trim_start_matches('/'), skip)
        } else if self.url.ends_with(".tar.xz") {
            // Validate the catalog length and hash before streaming the tar.
            // Keep the dictionary budget independent of the file budget.
            let decoder = lzma_rust2::XzReader::new_mem_limit(reader, false, 96 << 10);
            tree.tar(BufReader::with_capacity(65536, decoder))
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

/// Validate output in bounded chunks before replacing any installed build.
pub(super) fn publish(out: &Path, product: &[u8]) -> Result<(), String> {
    if product.is_empty() {
        return Err("refusing to publish an empty build".into());
    }
    let (tmp, mut file) = temporary(out).map_err(|e| e.to_string())?;
    let result = (|| {
        for chunk in product.chunks(65536) {
            file.write_all(chunk)?;
        }
        file.flush()?;
        drop(file);
        let mut input = File::open(&tmp)?;
        let mut buf = vec![0; 65536];
        for chunk in product.chunks(buf.len()) {
            input.read_exact(&mut buf[..chunk.len()])?;
            if chunk != &buf[..chunk.len()] {
                return Err(io::Error::other("build output changed"));
            }
        }
        if input.read(&mut buf[..1])? != 0 {
            return Err(io::Error::other("trailing data in build output"));
        }
        drop(input);
        fs::rename(&tmp, out)
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(format!("build publication: {e}"));
    }
    println!("elf: built {} ({} bytes)", out.display(), product.len());
    Ok(())
}

/// Only the runtime libraries already shipped with GCC are needed to
/// launch the local executable. Never mount the binary Node profile.
pub(super) fn load_node_runtime(tree: &mut Store) -> Result<(), String> {
    for name in ["musl", "libstdc++", "libgcc", "libatomic", "zlib"] {
        let p = packages("gcc").find(|p| p.id == name)
            .ok_or_else(|| format!("{name} missing from compiler profile"))?;
        let file = p.validate(&p.file()).map_err(|e| format!("{name}: {e}"))?;
        p.unpack(tree, file)?;
    }
    Ok(())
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
    if profile != "tcc-source" && !source(profile) {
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
    if let Some(app) = icons::profile(profile)
        && let Err(e) = app.export()
    {
        println!("elf: using the default icon for {profile} ({e})");
    }
    if profile == "steam-installer" {
        println!("elf: Debian installer only. Steam requires a GUI, Valve download and 32-bit runtime.");
    } else if profile == "telegram" {
        println!("elf: Telegram Desktop archives verified. Offline preview: bg elf --offline telegram");
    } else {
        println!("elf: {profile} ready");
    }
    Ok(())
}

pub fn load(fs: &mut Store, profile: &str) -> Result<(), String> {
    if matches!(profile, "servo" | "servo-media") {
        return servo::load(fs, profile, false);
    }
    for p in packages(profile) {
        let file = p
            .validate(&p.file())
            .map_err(|e| format!("{}: {e}, run elf install {profile}", p.id))?;
        p.unpack(fs, file)?;
    }
    finish_root(fs, profile)
}

/// Debian profile roots share the GNU loader and merged /usr layout.
fn glibc_root(profile: &str) -> bool {
    matches!(profile, "servo" | "servo-media" | "zed" | "chrome" | "dash" | "steam-installer" | "telegram" | "gdbus")
}

fn finish_root(tree: &mut Store, profile: &str) -> Result<(), String> {
    if matches!(profile, "gcc" | "g++" | "make" | "ninja" | "rustc" | "cargo") {
        // A rustc-only installation has libgcc's runtime, not the large GCC
        // package that normally supplies the unversioned linker name.
        if tree.files.contains_key("/usr/lib/libgcc_s.so.1")
            && !tree.files.contains_key("/usr/lib/libgcc_s.so")
        {
            tree.links.entry("/usr/lib/libgcc_s.so".into())
                .or_insert_with(|| "/usr/lib/libgcc_s.so.1".into());
        }
        if tree.files.contains_key("/usr/lib/ninja-build/bin/ninja") {
            tree.links.insert("/usr/bin/ninja".into(), "/usr/lib/ninja-build/bin/ninja".into());
        }
    }
    if glibc_root(profile) {
        // Debian uses a merged /usr layout. PT_INTERP has the traditional
        // /lib64 name, with its destination under /usr/lib64.
        for (old, target) in [("/lib64", "/usr/lib64"), ("/lib", "/usr/lib")] {
            tree.links.insert(old.into(), target.into());
        }
    }
    if matches!(profile, "servo" | "servo-media") {
        graphics::prepare(tree)?;
        if profile == "servo-media" {
            graphics::media(tree)?;
        }
    }
    if matches!(profile, "dash" | "steam-installer") {
        // Only these roots request a full POSIX shell. Resolve Debian's
        // /usr/bin/sh symlink for standard shebangs. Do not replace other
        // files under /bin or change the default native recipe interpreter.
        if tree.resolve("/usr/bin/sh").as_deref() != Ok("/usr/bin/dash")
            || tree.file("/usr/bin/dash").is_err()
        {
            return Err("expected Debian /usr/bin/sh -> dash".into());
        }
        if !tree.files.contains_key("/bin/sh") && !tree.dirs.contains("/bin/sh") {
            tree.links.entry("/bin/sh".into()).or_insert_with(|| "/usr/bin/sh".into());
        }
    }
    if profile == "chrome" {
        graphics::debian_trust(tree)?;
    }
    if matches!(profile, "chromium" | "chrome" | "telegram") {
        for face in ["DejaVuSans.ttf", "DejaVuSans-Bold.ttf"] {
            let key = format!("/usr/share/fonts/truetype/dejavu/{face}");
            if !tree.files.contains_key(&key) {
                return Err(format!("missing {profile} font: {key}"));
            }
        }
        graphics::fontconfig(tree);
    }
    if profile == "zed" && tree.file("/zed.app/libexec/zed-editor").is_err() {
        return Err("missing Zed editor executable".into());
    }
    if let Some(path) = entry(profile)
        && tree.file(path).is_err()
    {
        return Err(format!("{profile} binary missing after unpack"));
    }
    Ok(())
}

// The same compressed archive may belong to several tools. Extract each one
// only once and reject incompatible loader layouts before reading any files.
fn dependency_union(profiles: &[&str]) -> Result<Vec<Artifact>, String> {
    let mut ids = std::collections::BTreeSet::new();
    let mut selected = Vec::new();
    let mut debian = None;
    for &profile in profiles {
        if !source(profile) && entry(profile).is_none() {
            return Err(format!("unknown profile: {profile}"));
        }
        let glibc = glibc_root(profile);
        if !source(profile) && debian.replace(glibc).is_some_and(|old| old != glibc) {
            return Err("cannot combine Debian glibc and Alpine musl in one root".into());
        }
        for p in packages(profile) {
            if ids.insert(p.id) {
                selected.push(p);
            }
        }
    }
    Ok(selected)
}

pub(super) fn load_profiles(tree: &mut Store, profiles: &[&str], fixture: bool) -> Result<(), String> {
    use std::time::{Duration, Instant};

    let mut verify = Duration::ZERO;
    let mut unpack = Duration::ZERO;
    let mut slowest = (Duration::ZERO, "");
    let mut bytes = 0;
    let pins = dependency_union(profiles)?;
    let count = pins.len();
    for p in pins {
        if fixture {
            let start = Instant::now();
            let key = format!("/archives/{}", p.id);
            let data = tree.files.remove(&key).ok_or_else(|| format!("missing {key}"))?;
            if data.len() as u64 != p.bytes || format!("{:x}", Sha256::digest(data.as_slice())) != p.sha {
                return Err(format!("{}: fixture checksum mismatch", p.id));
            }
            verify += start.elapsed();
            bytes += p.bytes;
            let start = Instant::now();
            p.unpack(tree, data.as_slice())?;
            let elapsed = start.elapsed();
            unpack += elapsed;
            if slowest.1.is_empty() || elapsed > slowest.0 {
                slowest = (elapsed, p.id);
            }
        } else {
            let file = p.validate(&p.file()).map_err(|e| format!("{}: {e}, install required profiles first", p.id))?;
            p.unpack(tree, file)?;
        }
    }
    let start = fixture.then(Instant::now);
    for &profile in profiles {
        finish_root(tree, profile)?;
    }
    if let Some(start) = start.filter(|_| count > 0) {
        println!(
            "elf: packages count={count} bytes={bytes} verify_us={} unpack_us={} prepare_us={} slowest={} slowest_us={}",
            verify.as_micros(), unpack.as_micros(), start.elapsed().as_micros(),
            slowest.1, slowest.0.as_micros(),
        );
    }
    Ok(())
}

/// Create a fresh test root containing only the original checked package
/// inputs. Never pass the boot archive's home, settings or commands to
/// the fixed Chromium diagnostic.
pub(super) fn chromium_fixture(source: &mut Store, profile: &str) -> Result<Store, String> {
    if !matches!(profile, "chromium" | "chrome") {
        return Err("unsupported browser profile".into());
    }
    listed_archives(source, profile)
}

/// A packaged profile may include probe metadata and other files. Copy only
/// archives selected by our own catalog, never arguments, links or a home.
fn listed_archives(source: &mut Store, profile: &str) -> Result<Store, String> {
    let mut root = Store::new();
    for item in packages(profile) {
        let key = format!("/archives/{}", item.id);
        let data = source.files.remove(&key).ok_or_else(|| format!("missing {key}"))?;
        root.files.insert(key, data);
    }
    load_profiles(&mut root, &[profile], true)?;
    Ok(root)
}

/// Explicit, read-only desktop preview from the opt-in profile image.
/// The delivery archive belongs to /pkg. Never invoke commands from it.
pub(super) fn bundled(profile: &str) -> Result<Store, String> {
    if profile == "telegram" && let Some(root) = ready::telegram()? {
        return Ok(root);
    }
    let (path, max) = match profile {
        "telegram" => ("/pkg/telegram.tgz", 192 << 20),
        "gdbus" => ("/pkg/gdbus.tgz", 8 << 20),
        _ => return Err("unknown preview profile".into()),
    };
    let file = File::open(path).map_err(|e| format!("{path}: {e}"))?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    if !(1..=max).contains(&size) {
        return Err("invalid size for desktop profile".into());
    }
    let mut source = Store::new();
    source.archive(BufReader::with_capacity(65536, file.take(size)))?;
    listed_archives(&mut source, profile)
}

pub(super) fn load_fixture(tree: &mut Store, profile: &str) -> Result<(), String> {
    if matches!(profile, "servo" | "servo-media") {
        return servo::load(tree, profile, true);
    }
    load_profiles(tree, &[profile], true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn debian_scripts_use_dash_only_with_the_explicit_shell_profile() {
        let mut root = Store::new();
        let both = dependency_union(&["dash", "steam-installer"]).unwrap();
        assert_eq!(both.len(), 6);
        assert_eq!(both.iter().filter(|p| p.id == "deb-libc6").count(), 1);
        assert_eq!(entry("steam-installer"), Some("/usr/games/steam"));
        assert!(dependency_union(&["node", "dash"]).is_err());
        assert_eq!(root.command("/bin/sh"), Some("sh"));
        assert!(finish_root(&mut root, "dash").is_err());
        root.insert("/usr/bin/dash", vec![1]);
        root.links.insert("/usr/bin/sh".into(), "dash".into());
        finish_root(&mut root, "dash").unwrap();
        assert_eq!(root.command("/bin/sh"), None);
        assert_eq!(root.resolve("/bin/sh").unwrap(), "/usr/bin/dash");
        assert_eq!(root.command("/bin/mkdir"), Some("mkdir"));
        root.insert("/bin/sh", vec![9]);
        finish_root(&mut root, "dash").unwrap();
        assert_eq!(*root.file("/bin/sh").unwrap(), [9]);
    }

    #[test]
    fn gdbus_shares_only_required_gnu_libraries_with_the_desktop_client() {
        let pins = dependency_union(&["gdbus"]).unwrap();
        assert_eq!(entry("gdbus"), Some("/usr/bin/gdbus"));
        assert_eq!(pins.len(), 10);
        assert!(pins.iter().any(|p| p.id == "deb-libatomic1"));
        assert!(pins.iter().all(|p| p.url.starts_with("https://deb.debian.org/debian/")));
        assert!(pins.iter().map(|p| p.bytes).sum::<u64>() < 6_000_000);
        assert!(dependency_union(&["gdbus", "chromium"]).is_err());
        assert_eq!(dependency_union(&["gdbus", "telegram"]).unwrap().len(), 68);
        assert!(bundled("other").is_err());
    }

    #[test]
    fn bundled_client_requires_pinned_archives_in_a_clean_root() {
        let mut source = Store::new();
        source.insert("/home/.config", b"ignored".to_vec());
        source.insert("/test.args", b"ignored".to_vec());
        source.insert("/Telegram/Telegram", b"not a package".to_vec());
        assert!(listed_archives(&mut source, "telegram").err().unwrap().contains("missing /archives/"));
        for p in packages("telegram") {
            source.insert(&format!("/archives/{}", p.id), vec![0; 16]);
        }
        assert!(listed_archives(&mut source, "telegram").err().unwrap().contains("checksum mismatch"));
        assert_eq!(source.file("/test.args").unwrap().as_slice(), b"ignored");
        assert_eq!(source.file("/home/.config").unwrap().as_slice(), b"ignored");
    }

    #[test]
    fn telegram_reuses_gnu_libraries_without_installing_a_shell_or_another_browser() {
        let pins = dependency_union(&["telegram"]).unwrap();
        assert_eq!(entry("telegram"), Some("/Telegram/Telegram"));
        assert_eq!(pins.len(), 67);
        let client = pins.iter().find(|p| p.id == "telegram").unwrap();
        assert_eq!(client.bytes, 96_282_316);
        assert_eq!(client.url, "https://github.com/telegramdesktop/tdesktop/releases/download/v7.5.4/td-setup-linux-x64-7.5.4.tar.xz");
        assert_eq!(client.sha, "90431460a80947853ce4b5974da3b30fadbbb8968554ae25daa5b43100d8daf9");
        assert!(pins.iter().all(|p| p.id == "telegram" || p.url.starts_with("https://deb.debian.org/debian/")));
        for id in ["deb-libc6", "deb-libcairo2", "deb-libpangocairo-1_0-0", "deb-libpangoft2-1_0-0",
                   "deb-libwayland-client0", "deb-libwayland-cursor0", "deb-libwayland-egl1",
                   "deb-fonts-dejavu-core", "deb-libgtk-3-0t64", "deb-libxkbcommon0",
                   "deb-xkb-data", "deb-libc-bin", "deb-libegl1", "deb-libglvnd0",
                   "deb-libwayland-server0", "deb-libvulkan1", "deb-libgles2"] {
            assert!(pins.iter().any(|p| p.id == id));
        }
        assert!(!pins.iter().any(|p| matches!(p.id, "chrome" | "servo" | "musl" | "deb-dash")));
        assert!(dependency_union(&["telegram", "chromium"]).is_err());
        let shared = dependency_union(&["telegram", "chrome"]).unwrap();
        assert_eq!(shared.len(), packages("chrome").count() + 22);
    }

    #[test]
    #[ignore = "requires verified Telegram Desktop and Debian archives in ORBITA_TELEGRAM_CACHE"]
    fn unpack_original_telegram_without_executing_it() {
        let dir = PathBuf::from(std::env::var_os("ORBITA_TELEGRAM_CACHE").expect("ORBITA_TELEGRAM_CACHE"));
        let mut root = Store::new();
        for p in packages("telegram") {
            let path = dir.join(p.url.rsplit('/').next().unwrap());
            p.unpack(&mut root, p.validate(&path).unwrap()).unwrap();
        }
        finish_root(&mut root, "telegram").unwrap();
        let config = root.file("/etc/fonts/fonts.conf").unwrap();
        assert!(String::from_utf8_lossy(&config).contains("/usr/share/fonts"));
        for path in ["/usr/lib/locale/C.utf8/LC_CTYPE", "/usr/share/X11/xkb/rules/evdev",
                     "/usr/share/X11/xkb/symbols/ru", "/usr/share/X11/xkb/symbols/us"] {
            assert!(!root.file(path).unwrap().is_empty(), "{path}");
        }
        let file = root.file(entry("telegram").unwrap()).unwrap();
        assert_eq!(file.len(), 279_234_536);
        let icon = icons::profile("telegram").unwrap().png(&root, "/Telegram/Telegram").unwrap();
        assert_eq!(icon.len(), 21447);
        assert_eq!(format!("{:x}", Sha256::digest(file.as_slice())),
                   "739bd108eee6ade6274f9baa72047ed0c82db78a5313c29f3313adca3b2718e2");
        let exe = crate::image::Image::parse(&file).unwrap();
        let loader = exe.interpreter.as_deref().unwrap();
        assert_eq!(loader, "/lib64/ld-linux-x86-64.so.2");
        crate::image::Image::parse(&root.file(loader).unwrap()).unwrap();
        for key in ["libc.so.6", "libcairo.so.2", "libpangocairo-1.0.so.0", "libpangoft2-1.0.so.0",
                    "libfontconfig.so.1", "libgio-2.0.so.0", "libfreetype.so.6", "libglib-2.0.so.0",
                    "libwayland-client.so.0", "libwayland-cursor.so.0", "libwayland-egl.so.1",
                    "libgdk-3.so.0", "libgtk-3.so.0", "libxkbcommon.so.0", "libdbus-1.so.3"] {
            let path = format!("/usr/lib/x86_64-linux-gnu/{key}");
            assert!(!root.file(&path).unwrap().is_empty(), "{path}");
        }
    }

    #[test]
    fn chrome_uses_its_real_executable_and_only_the_gnu_loader() {
        let packages: std::collections::BTreeSet<_> = packages("chrome").map(|p| p.id).collect();
        assert_eq!(entry("chrome"), Some("/opt/google/chrome/chrome"));
        for id in ["chrome", "deb-libc6", "deb-libnss3", "deb-libnspr4", "deb-libsqlite3-0",
                   "deb-libgbm1", "deb-libasound2t64", "deb-fonts-dejavu-core", "deb-ca-certificates"] {
            assert!(packages.contains(id), "missing {id}");
        }
        assert!(packages.is_disjoint(&["musl", "chromium", "servo", "zed"].into_iter().collect()));
        assert!(dependency_union(&["chrome", "chromium"]).is_err());
        let shared = dependency_union(&["servo", "chrome"]).unwrap();
        assert_eq!(shared.iter().filter(|p| p.id == "deb-libc6").count(), 1);
    }

    #[test]
    #[ignore = "requires a local --cache populated by scripts/elf-fixture.py chrome"]
    fn unpack_original_chrome_and_resolve_its_interpreter_without_executing_it() {
        let dir = PathBuf::from(std::env::var_os("ORBITA_CHROME_CACHE").expect("ORBITA_CHROME_CACHE"));
        let mut root = Store::new();
        for p in packages("chrome") {
            let path = dir.join(p.url.rsplit('/').next().unwrap());
            p.unpack(&mut root, p.validate(&path).unwrap()).unwrap();
        }
        finish_root(&mut root, "chrome").unwrap();
        let file = root.file(entry("chrome").unwrap()).unwrap();
        let exe = crate::image::Image::parse(&file).unwrap();
        let loader = exe.interpreter.as_deref().unwrap();
        assert_eq!(loader, "/lib64/ld-linux-x86-64.so.2");
        crate::image::Image::parse(&root.file(loader).unwrap()).unwrap();
        for key in ["/opt/google/chrome/icudtl.dat", "/opt/google/chrome/resources.pak",
                    "/usr/lib/x86_64-linux-gnu/libnss3.so", "/etc/fonts/fonts.conf",
                    "/etc/ssl/certs/ca-certificates.crt"] {
            assert!(!root.file(key).unwrap().is_empty());
        }
        // Exercise the same parked-root path as execve without ever
        // transferring control to the downloaded process on this host.
        let mut active = crate::memory::Memory::default();
        let (original, n) = exe.load_program(&file, &mut active, std::iter::empty()).unwrap();
        assert_eq!(n, 0);
        let mut old = crate::memory::Memory::empty_slot(1).unwrap();
        active.exchange(&mut old).unwrap();
        let (loaded, reused) = exe.load_program(&file, &mut active, [&old].into_iter()).unwrap();
        // Two complete aligned, read-only PT_LOAD spans of the pinned build.
        assert_eq!(reused, 297_984_000);
        let before = old.read(original.entry, 1).unwrap()[0];
        assert_eq!(active.read(loaded.entry, 1).unwrap(), [before]);
        active.protect(crate::memory::down(loaded.entry), 4096, 3).unwrap();
        active.write(loaded.entry, &[before ^ 1]).unwrap();
        assert_eq!(old.read(original.entry, 1).unwrap(), [before]);
        println!("Chrome ELF {} bytes, loader {loader}, {} private files, reused {reused} bytes",
                 file.len(), root.files.len());
    }

    #[test]
    fn tools_share_package_bytes_and_require_the_same_loader_layout() {
        let tools = dependency_union(&["gcc", "make", "g++", "python3", "ninja"]).unwrap();
        let count = |id| tools.iter().filter(|p| p.id == id).count();
        assert_eq!(count("musl"), 1);
        assert_eq!(count("gcc"), 1);
        assert_eq!(count("python3"), 1);
        assert_eq!(count("ninja-build"), 1);
        assert!(dependency_union(&["zed", "rustc"]).is_err());
        assert!(dependency_union(&["python3", "unknown"]).is_err());
        assert_eq!(dependency_union(&["rustc", "cargo"]).unwrap().len(), packages("rustc").count());
    }

    #[test]
    fn published_product_spans_multiple_chunks_and_empty_update_keeps_previous_build() {
        let dst = std::env::temp_dir().join(format!("orbita-built-{}", orbita_pid()));
        let mut product = vec![8; 2 * 65536 + 3];
        product[65536] = 9;
        product[2 * 65536] = 1;
        publish(&dst, &product).unwrap();
        assert!(publish(&dst, &[]).is_err());
        assert_eq!(fs::read(&dst).unwrap(), product);
        fs::remove_file(dst).unwrap();
    }

    #[test]
    fn source_profiles_are_pinned_to_revisions_and_keep_tested_binaries_out() {
        for (src, binary) in [("zed-source", "zed"), ("servo-source", "servo"), ("bun-source", "bun")] {
            let pkgs = dependency_union(&["rustc", src, src]).unwrap();
            assert!(!pkgs.iter().any(|entry| entry.id == binary));
            let archive = pkgs.iter().find(|p| p.id == src).unwrap();
            let rev = archive.url.rsplit('/').next().unwrap();
            assert_eq!(rev.len(), 40);
            assert!(rev.bytes().all(|v| v.is_ascii_hexdigit()));
            assert!(archive.unpack(&mut Store::new(), &b"bad gzip"[..]).is_err());
        }
    }

    #[test]
    fn node_source_pulls_no_existing_node_or_v8_executable() {
        let inputs = dependency_union(&["gcc", "python3", "node-source", "node-source"]).unwrap();
        assert_eq!(inputs.iter().filter(|p| p.id == "node-source").count(), 1);
        assert!(inputs.iter().any(|p| p.id == "python3"));
        assert!(inputs.iter().any(|p| p.id == "g++"));
        assert!(!inputs.iter().any(|p| p.id == "nodejs" || p.id == "node"));
        let src = inputs.iter().find(|p| p.id == "node-source").unwrap();
        assert!(src.url.ends_with("/node-v22.24.0.tar.xz"));
        assert!(src.unpack(&mut Store::new(), &b"bad archive"[..]).is_err());
    }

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
                    .all(|name| name == "tcc-source" || source(name) || entry(name).is_some())
            );
            assert!(seen.insert(p.id));
        }
        for &(name, _) in PROGRAMS {
            let crt = if glibc_root(name) {
                "deb-libc6"
            } else {
                "musl"
            };
            assert!(packages(name).any(|p| p.id == crt));
        }
        assert_eq!(packages("other").count(), 0);
    }
    #[test]
    fn chromium_needs_regular_and_bold_fonts_without_importing_a_second_loader() {
        let fonts = packages("chromium")
            .filter(|p| p.url.ends_with(".deb"))
            .map(|p| p.id)
            .collect::<Vec<_>>();
        assert_eq!(fonts, ["deb-fonts-dejavu-core"]);
        let mut tree = Store::new();
        tree.insert(entry("chromium").unwrap(), vec![1]);
        let path = "/usr/share/fonts/truetype/dejavu";
        assert!(finish_root(&mut tree, "chromium").is_err());
        tree.insert(&format!("{path}/DejaVuSans.ttf"), vec![1]);
        assert!(finish_root(&mut tree, "chromium").is_err());
        tree.insert(&format!("{path}/DejaVuSans-Bold.ttf"), vec![2]);
        finish_root(&mut tree, "chromium").unwrap();
        let config = tree.file("/etc/fonts/fonts.conf").unwrap();
        let xml = std::str::from_utf8(&config).unwrap();
        assert!(xml.contains("<dir>/usr/share/fonts</dir>"));
        assert!(tree.dirs.contains("/tmp/fontconfig"));
        assert!(!tree.links.contains_key("/lib64"));
    }

    #[test]
    fn media_is_opt_in_and_shares_the_verified_servo_runtime() {
        let ordinary: std::collections::BTreeSet<_> = packages("servo").map(|p| p.id).collect();
        let media: std::collections::BTreeSet<_> = packages("servo-media").map(|p| p.id).collect();
        assert!(ordinary.is_subset(&media));
        assert_eq!(entry("servo-media"), entry("servo"));
        assert_eq!(dependency_union(&["servo-media", "servo"]).unwrap().len(), media.len());
        for id in ["deb-libvpx9", "deb-libopus0", "deb-libvorbis0a",
            "deb-gstreamer1_0-plugins-base", "deb-gstreamer1_0-plugins-good"] {
            assert!(media.contains(id) && !ordinary.contains(id));
        }
        assert!(dependency_union(&["servo-media", "tcc"]).is_err());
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
        assert!(load_fixture(&mut fs, "tcc").is_err());
    }

    #[test]
    fn toolchain_profiles_share_exact_dependencies_and_never_run_package_scripts() {
        let ids = |name: &str| packages(name).map(|p| p.id).collect::<Vec<_>>();
        for alias in ["g++", "make", "ninja"] {
            assert_eq!(ids(alias), ids("gcc"));
        }
        assert_eq!(ids("cargo"), ids("rustc"));
        assert!(ids("gcc").contains(&"libstdc++-dev"));
        assert!(ids("rustc").contains(&"binutils"));
        assert!(!ids("python3").contains(&"gcc"));
        let mut tree = Store::new();
        tree.insert("/usr/lib/ninja-build/bin/ninja", b"build".to_vec());
        tree.insert("/bin/ls", b"existing".to_vec());
        finish_root(&mut tree, "ninja").unwrap();
        assert_eq!(&*tree.file("/usr/bin/ninja").unwrap(), b"build");
        assert_eq!(tree.command("/bin/sh"), Some("sh"));
        assert_eq!(tree.command("/bin/ls"), None);
        assert_eq!(&*tree.file("/bin/ls").unwrap(), b"existing");
    }

    #[test]
    fn rust_uses_the_runtime_linker_alias_without_replacing_a_development_package() {
        let mut tree = Store::new();
        tree.insert("/usr/bin/rustc", b"compiler".to_vec());
        tree.insert("/usr/lib/libgcc_s.so.1", b"runtime".to_vec());
        finish_root(&mut tree, "rustc").unwrap();
        assert_eq!(&*tree.file("/usr/lib/libgcc_s.so").unwrap(), b"runtime");
        let mut tree = Store::new();
        tree.insert("/usr/bin/cargo", vec![]);
        tree.insert("/usr/lib/libgcc_s.so.1", vec![1]);
        tree.insert("/usr/lib/libgcc_s.so", vec![2]);
        finish_root(&mut tree, "cargo").unwrap();
        assert_eq!(&*tree.file("/usr/lib/libgcc_s.so").unwrap(), &[2]);
    }

    #[test]
    fn zed_bundles_the_real_editor_and_uses_the_merged_usr_loader() {
        let mut fs = Store::new();
        assert_eq!(entry("zed"), Some("/zed.app/bin/zed"));
        assert!(packages("zed").any(|p| p.id == "zed"));
        assert!(packages("zed").any(|p| p.id == "deb-libasound2t64"));
        assert!(!packages("zed").any(|p| p.id == "servo"));
        fs.insert("/usr/lib64/ld-linux-x86-64.so.2", b"loader".to_vec());
        fs.insert("/zed.app/bin/zed", b"cli".to_vec());
        assert!(finish_root(&mut fs, "zed").is_err());
        fs.insert("/zed.app/libexec/zed-editor", b"editor".to_vec());
        finish_root(&mut fs, "zed").unwrap();
        assert_eq!(&*fs.file("/lib64/ld-linux-x86-64.so.2").unwrap(), b"loader");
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
