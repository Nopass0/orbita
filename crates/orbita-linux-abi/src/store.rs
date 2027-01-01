//! Guest filesystem overlay. Archives are read only into the process's
//! memory. No archive entry is ever unpacked into the Orbita system tree.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
use crate::memory::Result;
use alloc::collections::{BTreeMap, BTreeSet};
#[cfg(feature = "tools")]
use std::io::Read;
use alloc::rc::Rc;

#[cfg(all(feature = "desktop-profile", not(feature = "tools")))]
mod directory;
#[cfg(all(feature = "desktop-profile", not(feature = "tools")))]
pub(crate) use directory::{Directory, Record};
#[cfg(all(feature = "source-desktop", not(any(feature = "tools", target_os = "orbita"))))]
pub(crate) mod desktop;
pub(crate) mod blocks;
mod input;
#[cfg(all(feature = "source-dynamic", not(any(feature = "tools", target_os = "orbita"))))]
pub(crate) mod linked;
#[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
pub(crate) mod pending;
#[cfg(not(feature = "tools"))]
mod snapshot;
#[cfg(not(feature = "tools"))]
pub(crate) use snapshot::edit;
#[cfg(not(feature = "tools"))]
pub use snapshot::Content;
#[cfg(feature = "tools")]
/// A private file owned by the command-line client.
pub type Content = Vec<u8>;
#[cfg(feature = "tools")]
pub(crate) fn edit(bytes: &mut Bytes) -> Result<&mut Vec<u8>> {
    Ok(Rc::make_mut(bytes))
}
pub use input::Source;
use input::Limited;

const MAX_EXPANDED: u64 = 768 << 20;
const MAX_ENTRIES: usize = 65536;
/// Shared storage for file contents. Writers use copy-on-write.
pub type Bytes = Rc<Content>;

/// Normalize a guest path relative to its working directory, stopping at the root.
pub fn path(base: &str, name: &str) -> Result<String> {
    joined_path(base, name, None)
}

fn joined_path(base: &str, name: &str, suffix: Option<&str>) -> Result<String> {
    if name.is_empty() {
        return Err(2);
    }
    if name.len() > 4096 || name.contains('\0') {
        return Err(36);
    }
    let base = if name.starts_with('/') { "" } else { base };
    let extra = suffix.map_or(0, |s| s.len().min(4096));
    let mut result = String::with_capacity(base.len().min(4096) + name.len() + 2 + extra);
    append_parts(&mut result, base);
    append_parts(&mut result, name);
    if let Some(suffix) = suffix {
        // The expanded link and its raw suffix are checked before any
        // suffix components disappear. The root occupies one byte.
        if result.len().max(1).saturating_add(suffix.len()) > 4096
            || result.contains('\0')
            || suffix.contains('\0')
        {
            return Err(36);
        }
        append_parts(&mut result, suffix);
    }
    if result.is_empty() {
        result.push('/');
    }
    if result.len() > 4096 {
        return Err(36);
    }
    // A long relative path may collapse to a short directory name.
    // Avoid retaining the unused input in a descriptor or a store key.
    if result.len() < result.capacity() / 2 {
        result.shrink_to_fit();
    }
    Ok(result)
}

fn append_parts(result: &mut String, text: &str) {
    // Build the final path directly. The leading slash of each component
    // is also the byte boundary to truncate to on "..", even in UTF-8.
    for s in text.split('/') {
        match s {
            "" | "." => {}
            ".." => result.truncate(result.rfind('/').unwrap_or(0)),
            _ => {
                result.push('/');
                result.push_str(s);
            }
        }
    }
}

/// Return the parent of an absolute path, keeping the root its own parent.
pub fn parent(p: &str) -> &str {
    p.rsplit_once('/')
        .map(|v| v.0)
        .filter(|s| !s.is_empty())
        .unwrap_or("/")
}

// Only canonical guest paths reach this check. Do not reserve similarly
// named package directories such as /process, /system or /sys-tools.
pub(crate) fn is_kernel_tree(key: &str) -> bool {
    key == "/proc" || key.starts_with("/proc/") || key == "/sys" || key.starts_with("/sys/")
}

#[derive(Clone, Default)]
/// Private filesystem for a command tree including its descendants.
pub struct Store {
    /// File contents indexed by canonical guest path.
    pub files: BTreeMap<String, Bytes>,
    // A private, writable file has exactly one backing. Additional names
    // for a block file resolve to its primary key in the hardlink table.
    pub(crate) blocks: BTreeMap<String, Rc<blocks::File>>,
    pool: blocks::Pool,
    // Separate, typed handles. No missing body can masquerade as Content.
    #[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
    pub(crate) pending: pending::Pending,
    #[cfg(all(feature = "source-resources", not(any(feature = "tools", target_os = "orbita"))))]
    pub(crate) resources: Option<Rc<desktop::file::resources::Bound>>,
    // Set by v5 images with helpers or a linked source admission. The retained
    // references distinguish a checked file from a replacement or COW edit.
    command_images: BTreeMap<String, Bytes>,
    #[cfg(all(feature = "command-pages", not(any(feature = "tools", target_os = "orbita"))))]
    pub(crate) command_pages: Option<crate::image::command::pages::Monitor>,
    /// Link targets as written, relative or absolute.
    pub links: BTreeMap<String, String>,
    // Extra names map directly to a primary key, independent of symlinks.
    pub(crate) hardlinks: BTreeMap<String, String>,
    /// Known directories including the root.
    pub dirs: BTreeSet<String>,
    // Explicit owner/group/other permission bits for the private overlay.
    // Never import privilege bits from an archive or change the host mode.
    /// Explicit owner, group and other permission bits.
    pub modes: BTreeMap<String, u64>,
    // Sparse Linux stat timespec pairs for atime, mtime and ctime.
    /// Access, modification and change time pairs in seconds and nanoseconds.
    pub times: BTreeMap<String, [[u64; 2]; 3]>,
}
impl Store {
    // This protection is scoped to the selected command's own mount.
    pub(crate) fn immutable_path(&self, key: &str) -> bool {
        #[cfg(all(feature = "source-resources", not(any(feature = "tools", target_os = "orbita"))))]
        if self.resources.as_ref().is_some_and(|data| data.protects(key)) {
            return true;
        }
        is_kernel_tree(key)
    }

    #[cfg(all(feature = "source-resources", not(any(feature = "tools", target_os = "orbita"))))]
    pub(crate) fn data_file(&self, key: &str) -> bool {
        self.resources.as_ref().is_some_and(|data| data.data(key))
    }

    // The runtime supplies procfs and sysfs. Never derive write access to their
    // entries from a package mode or from the ordinary overlay defaults.
    pub(crate) fn permissions(&self, key: &str) -> Option<u64> {
        if !is_kernel_tree(key) {
            return self.modes.get(key).copied();
        }
        Some(if key == "/proc/self/fdinfo" {
            0o500
        } else if key.starts_with("/proc/self/fdinfo/") {
            0o400
        } else if self.dirs.contains(key) {
            0o555
        } else if self.links.contains_key(key) {
            0o777
        } else if key == "/proc/self/auxv" {
            0o400
        } else {
            0o444
        })
    }

    /// Create the initial directory layout for a process.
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
            "/proc/self/fdinfo",
            "/proc/self/ns",
            "/proc/self/task",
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
    /// Map one complete v5 command. Name resolution never consults a
    /// filesystem outside this process. Mutable files detach on first write.
    #[cfg(not(feature = "tools"))]
    pub fn from_command(
        volume: alloc::sync::Arc<Vec<u8>>,
    ) -> core::result::Result<(Self, String), &'static str> {
        let command = crate::image::command::plan::Command::new(volume)?;
        Ok(Self::mount_command(&command))
    }

    /// Create a fresh tree from a complete, immutable window admission.
    #[cfg(not(feature = "tools"))]
    pub(crate) fn from_window(
        program: &crate::image::command::WindowProgram,
    ) -> core::result::Result<(Self, String), &'static str> {
        Ok(Self::mount_command(program.command()))
    }

    #[cfg(not(feature = "tools"))]
    pub(crate) fn mount_command(
        files: &crate::image::command::plan::Command,
    ) -> (Self, String) {
        use crate::image::command::INTERPRETER;
        let volume = files.volume();
        let mut fs = Self::new();
        #[cfg(all(feature = "command-pages", not(any(feature = "tools", target_os = "orbita"))))]
        if !cfg!(feature = "parallel-quantum") {
            fs.command_pages = Some(Default::default());
        }
        let name = files.program().name();
        let on_path = format!("/usr/bin/{name}");
        // Directory::read restricts every /opt entry to this program's
        // directory and reserves the actual executable and its descendants.
        // Applications resolving assets via /proc/self/exe see that directory.
        // Private libraries sort before all flat SONAMEs. Only programs
        // may be exec targets, even if an invocation changes file modes.
        let private_code = !files.helpers().is_empty()
            || files.libraries().next().is_some_and(|lib| lib.name.starts_with('/'));
        let executable = if private_code || files.resources().any(|r| r.name.starts_with("/opt/")) {
            let path = format!("/opt/{name}/{name}");
            fs.links.insert(on_path, path.clone());
            path
        } else {
            on_path
        };
        // Transfer each constructed path to the mode table instead of
        // allocating a third key and immediately dropping the original.
        let mut attach = |path: String, content| {
            fs.install(&path, content);
            if private_code {
                fs.command_images.insert(path.clone(), fs.files[&path].clone());
            }
            fs.modes.insert(path, 0o555);
        };
        attach(executable.clone(), Content::program(files.program()));
        attach(INTERPRETER.into(), Content::program(files.linker()));
        for helper in files.helpers() {
            attach(
                ["/opt/", name, "/", helper.name()].concat(),
                Content::program(helper),
            );
        }
        for lib in files.libraries() {
            let (path, mode) = if lib.name.starts_with('/') {
                (lib.name.to_owned(), 0o444)
            } else {
                (["/usr/lib/x86_64-linux-gnu/", lib.name].concat(), 0o555)
            };
            fs.install(&path, Content::window(volume.clone(), lib.bytes));
            fs.modes.insert(path, mode);
        }
        for data in files.resources() {
            fs.install(data.name, Content::window(volume.clone(), data.bytes));
            fs.modes.insert(data.name.into(), 0o444);
        }
        (fs, executable)
    }

    // Check the resolved program before shebang dispatch and the linker
    // before mapping. A user's chmod, rename or private copy cannot add a
    // program to the command. The interpreter is never a helper.
    pub(crate) fn code_file(&self, key: &str, interpreter: bool) -> Result<Bytes> {
        let resolved = self.resolve(key)?;
        #[cfg(all(feature = "source-resources", not(any(feature = "tools", target_os = "orbita"))))]
        if self.data_file(&resolved) { return Err(13); }
        #[cfg(all(feature = "source-tools", not(any(feature = "tools", target_os = "orbita"))))]
        if self.resources.as_ref().is_some_and(|r| r.is_tool(&resolved)) { return Err(13); }
        #[cfg(all(feature = "source-widget", not(any(feature = "tools", target_os = "orbita"))))]
        if self.resources.as_ref().is_some_and(|r| r.is_widget(&resolved)) { return Err(13); }
        #[cfg(all(feature = "source-origin", not(any(feature = "tools", target_os = "orbita"))))]
        if self.resources.as_ref().is_some_and(|r| r.is_origin_module(&resolved)) { return Err(13); }
        if is_kernel_tree(&resolved) || self.blocks.contains_key(&resolved) {
            return Err(13);
        }
        let bytes = self.resolved_file(&resolved)?;
        if !self.command_images.is_empty()
            && (interpreter != (key == crate::image::command::INTERPRETER)
                || !self
                    .command_images
                    .get(key)
                    .is_some_and(|p| Rc::ptr_eq(p, &bytes))
                || self.modes.get(key).is_none_or(|mode| mode & 0o100 == 0))
        {
            return Err(13);
        }
        Ok(bytes)
    }

    /// Ensure a directory and every ancestor exist in this tree.
    pub fn mkdir_all(&mut self, mut dir: &str) {
        // Sibling files usually share a parent. A borrowed lookup avoids
        // allocating and dropping a duplicate directory key for each one.
        if self.dirs.contains(dir) {
            return;
        }
        while self.dirs.insert(dir.into()) && dir != "/" {
            dir = parent(dir)
        }
    }
    /// Install file contents and create any missing parent directories.
    pub fn insert(&mut self, key: &str, data: Vec<u8>) {
        self.install(key, data.into());
    }
    fn install(&mut self, key: &str, data: Content) {
        let primary = self.hardlinks.get(key).cloned();
        let key = primary.as_deref().unwrap_or(key);
        self.mkdir_all(parent(key));
        #[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
        self.pending.files.remove(key);
        self.links.remove(key);
        if self.blocks.remove(key).is_none() && !self.files.contains_key(key) {
            self.times.remove(key);
        }
        self.files.insert(key.into(), Rc::new(data));
        self.refresh_names(key);
    }
    /// Follow symbolic links within the tree with a bounded traversal.
    pub fn resolve(&self, key: &str) -> Result<String> {
        let key = Self::follow(&self.links, key)?;
        Ok(self.hardlinks.get(&key).cloned().unwrap_or(key))
    }

    // Archive hard links are normalized into the same bounded link graph.
    // User-created hard links only exist on a complete mutable Store.
    fn follow(links: &BTreeMap<String, String>, key: &str) -> Result<String> {
        Self::follow_until(links, key, |_| false)
    }

    /// A mounted subtree owns every name below it, including names
    /// reached through a link located outside that subtree.
    pub(crate) fn resolve_until(&self, key: &str, mounted: impl Fn(&str) -> bool) -> Result<String> {
        let name = Self::follow_until(&self.links, key, &mounted)?;
        if mounted(&name) {
            return Ok(name);
        }
        Ok(self.hardlinks.get(&name).cloned().unwrap_or(name))
    }

    fn follow_until(
        links: &BTreeMap<String, String>, key: &str, mounted: impl Fn(&str) -> bool,
    ) -> Result<String> {
        use alloc::borrow::Cow;
        let mut key = Cow::Borrowed(key);
        for _ in 0..40 {
            if mounted(&key) {
                return Ok(key.into_owned());
            }
            let mut next = None;
            for end in key
                .match_indices('/')
                .map(|p| p.0)
                .skip(1)
                .chain(core::iter::once(key.len()))
            {
                let prefix = &key[..end];
                if let Some(link) = links.get(prefix) {
                    next = Some(joined_path(parent(prefix), link, Some(&key[end..]))?);
                    break;
                }
            }
            if let Some(p) = next {
                key = Cow::Owned(p);
            } else {
                return Ok(key.into_owned());
            }
        }
        Err(40)
    }
    // Virtual executable names backed by Orbita's command interpreter.
    // A real file, directory or symbolic link always takes precedence.
    /// Resolve a built-in command when no explicit filesystem entry masks it.
    pub fn command<'a>(&self, key: &'a str) -> Option<&'a str> {
        let name = key
            .strip_prefix("/bin/")
            .or_else(|| key.strip_prefix("/usr/bin/"))?;
        if !matches!(
            name,
            "sh" | "env"
                | "echo"
                | "printf"
                | "true"
                | "false"
                | "test"
                | "pwd"
                | "dirname"
                | "basename"
                | "mkdir"
                | "touch"
                | "rm"
                | "cp"
                | "cat"
                | "uname"
        ) || self.has_file(key)
            || self.dirs.contains(key)
            || self.links.contains_key(key)
        {
            return None;
        }
        Some(name)
    }

    pub(crate) fn has_file(&self, key: &str) -> bool {
        #[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
        if !self.pending.files.is_empty() && self.pending.files.contains_key(key) {
            return true;
        }
        self.files.contains_key(key) || self.block(key).is_some()
    }

    pub(crate) fn block(&self, key: &str) -> Option<&blocks::File> {
        if self.blocks.is_empty() {
            return None;
        }
        let key = self.hardlinks.get(key).map_or(key, String::as_str);
        self.blocks.get(key).map(Rc::as_ref)
    }

    pub(crate) fn file_len(&self, key: &str) -> Option<usize> {
        #[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
        if let Some(file) = self.pending.files.get(key) {
            return Some(file.len);
        }
        self.files.get(key).map(|v| v.len()).or_else(|| self.block(key).map(blocks::File::len))
    }

    pub(crate) fn file_names(&self) -> impl Iterator<Item = &String> {
        let names = self.files.keys().chain(self.blocks.keys()).chain(
            self.hardlinks.iter().filter(|(_, key)| self.blocks.contains_key(*key)).map(|(k, _)| k),
        );
        #[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
        let names = names.chain(self.pending.files.keys());
        names
    }

    pub(crate) fn under(&self, prefix: &str) -> impl Iterator<Item = &String> {
        let names = self.files.range(prefix.to_owned()..)
            .map(|(k, _)| k).take_while(move |k| k.starts_with(prefix))
            .chain(self.blocks.range(prefix.to_owned()..)
                .map(|(k, _)| k).take_while(move |k| k.starts_with(prefix)))
            .chain(self.hardlinks.range(prefix.to_owned()..)
                .take_while(move |(k, _)| k.starts_with(prefix))
                .filter(|(_, key)| self.blocks.contains_key(*key)).map(|(k, _)| k));
        #[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
        let names = names.chain(self.pending.files.range(prefix.to_owned()..)
            .map(|(k, _)| k).take_while(move |k| k.starts_with(prefix)));
        names
    }

    /// Resolve a path and borrow the shared contents of a regular file.
    pub fn file(&self, key: &str) -> Result<Bytes> {
        let key = self.resolve(key)?;
        self.resolved_file(&key)
    }

    fn resolved_file(&self, key: &str) -> Result<Bytes> {
        if let Some(file) = self.block(key) {
            return file.snapshot();
        }
        #[cfg(all(feature = "demand-libraries", not(feature = "tools")))]
        if let Some(file) = self.pending.files.get(key) {
            return file.full();
        }
        self.files
            .get(key)
            .cloned()
            .ok_or(if self.dirs.contains(key) { 21 } else { 2 })
    }
    #[cfg(feature = "tools")]
    /// Import a bounded gzip stream containing a tar filesystem.
    pub fn archive(&mut self, input: impl Read) -> core::result::Result<(), String> {
        let decoder = flate2::read::MultiGzDecoder::new(input);
        self.tar(decoder)
    }

    #[cfg(not(feature = "tools"))]
    /// Index a verified read-only tar image starting at an exact byte offset.
    /// No part of the underlying allocation can be mutated through the index.
    pub fn snapshot(
        &mut self,
        volume: alloc::sync::Arc<Vec<u8>>,
        position: usize,
    ) -> core::result::Result<(), String> {
        self.tar(snapshot::Snapshot { volume, position })
    }

    /// Read a tar filesystem without extracting entries into the host.
    pub fn tar(&mut self, input: impl Source) -> core::result::Result<(), String> {
        self.tar_tree(input, None)
    }

    #[cfg(feature = "tools")]
    /// The caller verifies the exact pinned archive before selecting this
    /// path. Accept the big upstream test corpora on the wire, never in RAM.
    pub fn sources(
        &mut self,
        input: impl Read,
        root: &str,
        omit: &str,
    ) -> core::result::Result<(), String> {
        self.tar_tree(flate2::read::MultiGzDecoder::new(input), Some((root, omit)))
    }
}

// Use the same record parser for complete file data and for a detached
// directory of extents. No partial file can be installed into a Store.
impl<R: Source> Archive<R> for Store {
    type Entry = Content;

    fn payload(
        input: &mut Limited<R>,
        size: usize,
        pad: usize,
    ) -> core::result::Result<Content, String> {
        let bytes = input.entry(size)?;
        input
            .read_exact(&mut [0; 512][..pad])
            .map_err(|e| format!("short archive: {e}"))?;
        Ok(bytes)
    }

    fn regular(&mut self, key: &str, bytes: Content) {
        self.install(key, bytes);
    }

    fn directory(&mut self, key: &str) {
        self.mkdir_all(key);
    }

    fn link(&mut self, key: String, target: String) {
        self.mkdir_all(parent(&key));
        self.files.remove(&key);
        self.links.insert(key, target);
    }
}

trait Archive<R: Source> {
    type Entry;
    fn payload(
        input: &mut Limited<R>,
        size: usize,
        pad: usize,
    ) -> core::result::Result<Self::Entry, String>;
    fn regular(&mut self, key: &str, bytes: Self::Entry);
    fn directory(&mut self, key: &str);
    fn link(&mut self, key: String, target: String);

    fn tar_tree(
        &mut self,
        input: R,
        source: Option<(&str, &str)>,
    ) -> core::result::Result<(), String> {
        fn field(bytes: &[u8]) -> core::result::Result<&str, String> {
            core::str::from_utf8(bytes.split(|&c| c == 0).next().unwrap())
                .map_err(|_| "archive name is not UTF-8".into())
        }
        fn number(bytes: &[u8]) -> core::result::Result<u64, String> {
            u64::from_str_radix(field(bytes)?.trim(), 8)
                .map_err(|_| "invalid tar size or checksum".into())
        }
        fn read(r: &mut Limited<impl Source>, out: &mut [u8]) -> core::result::Result<(), String> {
            r.read_exact(out).map_err(|e| format!("short archive: {e}"))
        }
        let (limit, count) = if source.is_some() {
            (1024_u64 << 20, 300_000)
        } else {
            (MAX_EXPANDED, MAX_ENTRIES)
        };
        let mut input = Limited::new(input, limit + 1);
        let mut entries = 0;
        let mut retained = 0;
        let mut resident = 0_u64;
        // Only omitted source entries need a discard buffer. A normal
        // snapshot or sparse directory does not allocate one.
        let mut scratch = Vec::new();
        let mut hdr = [0u8; 512];
        let mut long_name = None;
        let mut long_link = None;
        loop {
            if input.read(&mut hdr[..1])? == 0 {
                break;
            }
            read(&mut input, &mut hdr[1..])?;
            if hdr.iter().all(|&b| b == 0) {
                continue;
            }
            entries += 1;
            if entries > count {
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
            if size > input.remaining || size > 512 << 20 {
                return Err("oversized tar entry".into());
            }
            let kind = hdr[156];
            if matches!(kind, b'L' | b'K' | b'x' | b'g') && size > 65536 {
                return Err("oversized tar metadata".into());
            }
            let pad = (512 - size as usize % 512) % 512;
            let metadata = matches!(kind, b'L' | b'K' | b'x' | b'g');
            let key = if metadata {
                None
            } else {
                let mut name = field(&hdr[..100])?.to_string();
                if &hdr[257..263] == b"ustar\0" && hdr[345] != 0 {
                    name = format!("{}/{name}", field(&hdr[345..500])?)
                }
                let name = long_name.take().unwrap_or(name);
                if name.starts_with('/') || name.split('/').any(|s| s == "..") {
                    return Err("expected a relative archive path".into());
                }
                let key = path("/", &name).map_err(|_| "invalid archive path")?;
                if let Some((root, omit)) = source {
                    let rel = key.trim_start_matches('/');
                    let (folder, rest) = rel.split_once('/').unwrap_or((rel, ""));
                    if folder != root {
                        return Err("unexpected source archive root".into());
                    }
                    if !omit.is_empty() && rest.split('/').next() == Some(omit) {
                        long_link = None;
                        let mut skip = size as usize + pad;
                        if skip != 0 && scratch.is_empty() {
                            scratch.resize(65536, 0);
                        }
                        while skip > 0 {
                            let n = skip.min(scratch.len());
                            read(&mut input, &mut scratch[..n])?;
                            skip -= n;
                        }
                        continue;
                    }
                    retained += 1;
                    resident += size;
                    if resident > MAX_EXPANDED || retained > MAX_ENTRIES {
                        return Err("source tree too large".into());
                    }
                }
                Some(key)
            };
            if metadata {
                let bytes = input.entry(size as usize)?;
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
                    _ => return Err("invalid tar metadata".into()),
                }
            }
            let bytes = Self::payload(&mut input, size as usize, pad)?;
            let key = key.ok_or("invalid tar header")?;
            let target = long_link
                .take()
                .unwrap_or(field(&hdr[157..257])?.to_string());
            // A package can contain a mount point. Neither its contents
            // nor an alias at that name may replace the runtime's tree.
            if is_kernel_tree(&key)
                || key.starts_with("/.SIGN.")
                || matches!(key.as_str(), "/.PKGINFO" | "/.INSTALL")
            {
                continue;
            }
            match kind {
                0 | b'0' => self.regular(&key, bytes),
                b'5' => self.directory(&key),
                b'1' | b'2' => {
                    let target = if kind == b'1' {
                        path("/", &target).map_err(|_| "invalid hard link")?
                    } else {
                        target
                    };
                    self.link(key, target);
                }
                _ => {}
            }
        }
        if source.is_some() && retained == 0 {
            return Err("missing source tree".into());
        }
        if input.remaining == 0 || entries == 0 || long_name.is_some() || long_link.is_some() {
            return Err("incomplete or oversized archive".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(tar: &mut Vec<u8>, name: &str, data: &[u8]) {
        add_entry(tar, name, data, b'0', "");
    }

    fn add_entry(tar: &mut Vec<u8>, name: &str, data: &[u8], kind: u8, link: &str) {
        let mut hdr = [0u8; 512];
        hdr[..name.len()].copy_from_slice(name.as_bytes());
        hdr[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
        hdr[148..156].fill(b' ');
        hdr[156] = kind;
        hdr[157..157 + link.len()].copy_from_slice(link.as_bytes());
        let sum: u64 = hdr.iter().map(|&b| b as u64).sum();
        hdr[148..154].copy_from_slice(format!("{sum:06o}").as_bytes());
        tar.extend(hdr);
        tar.extend(data);
        tar.resize(tar.len().next_multiple_of(512), 0);
    }

    #[test]
    fn archives_cannot_supply_cpu_files_or_redirect_sysfs() {
        let mut tar = Vec::new();
        add_entry(&mut tar, "./sys/", b"", b'5', "");
        add_entry(&mut tar, "sys", b"", b'2', "/tmp");
        add_entry(&mut tar, "sys/devices", b"", b'2', "/tmp");
        add(&mut tar, "sys//devices/system/./cpu/online", b"4-7");
        add(&mut tar, "system/data", b"ok");
        add(&mut tar, "sys-tools/version", b"2");
        let mut fs = Store::new();
        fs.tar(&tar[..]).unwrap();
        assert!(fs.dirs.contains("/sys"));
        assert!(!fs.links.contains_key("/sys"));
        assert!(!fs.links.contains_key("/sys/devices"));
        assert_eq!(fs.file("/sys/devices/system/cpu/online"), Err(2));
        assert_eq!(fs.file("/system/data").unwrap().as_slice(), b"ok");
        assert_eq!(fs.file("/sys-tools/version").unwrap().as_slice(), b"2");
    }

    #[test]
    fn archives_cannot_supply_process_files_or_redirect_the_proc_tree() {
        let mut tar = Vec::new();
        add_entry(&mut tar, "./proc/", b"", b'5', "");
        add_entry(&mut tar, "proc", b"", b'2', "/tmp");
        add_entry(&mut tar, "proc/self/exe", b"", b'1', "bin/other");
        add(&mut tar, "proc//self/./uid_map", b"untrusted");
        add(&mut tar, "proc/self/cmdline", b"other");
        add(&mut tar, "process/data", b"ok");
        add_entry(&mut tar, "tmp/self", b"", b'2', "/proc/self");
        let mut fs = Store::new();
        fs.insert("/proc/self/cmdline", b"original".to_vec());
        fs.tar(&tar[..]).unwrap();
        assert!(fs.dirs.contains("/proc/self/fd"));
        assert!(!fs.links.contains_key("/proc"));
        assert!(!fs.links.contains_key("/proc/self/exe"));
        assert_eq!(fs.file("/proc/self/uid_map"), Err(2));
        assert_eq!(fs.file("/tmp/self/cmdline").unwrap().as_slice(), b"original");
        assert_eq!(fs.code_file("/tmp/self/cmdline", false), Err(13));
        assert_eq!(fs.file("/process/data").unwrap().as_slice(), b"ok");
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn mounted_entries_share_verified_bytes_until_the_first_private_write() {
        use alloc::sync::Arc;
        let mut tar = Vec::new();
        add(&mut tar, "test/first", b"alpha");
        add(&mut tar, "test/second", b"beta");
        let mut volume = vec![1; 71];
        volume.extend_from_slice(&tar);
        let volume = Arc::new(volume);
        let mut tree = Store::new();
        tree.snapshot(volume.clone(), 71).unwrap();
        let old = tree.file("/test/first").unwrap();
        let original = &volume[71+512..71+517];
        assert_eq!(old.as_ptr(), original.as_ptr());
        let peer = tree.clone();
        let file = tree.files.get_mut("/test/first").unwrap();
        edit(file).unwrap()[0] = b'A';
        let private = file.as_ptr();
        edit(file).unwrap()[1] = b'L';
        assert_eq!(private, file.as_ptr());
        assert_ne!(private, original.as_ptr());
        assert_eq!(file.as_slice(), b"ALpha");
        assert_eq!(original, b"alpha");
        assert_eq!(peer.file("/test/first").unwrap().as_slice(), original);
        assert_eq!(tree.file("/test/second").unwrap().as_ptr(), volume[71+1536..].as_ptr());
        assert!(Store::new().snapshot(volume, usize::MAX).is_err());
    }

    #[cfg(not(feature = "tools"))]
    #[test]
    fn a_short_volume_cannot_publish_the_unfinished_record() {
        use alloc::sync::Arc;
        let mut tar = Vec::new();
        add(&mut tar, "short", b"content");
        for end in [0, 512, 518, 519, 1023] {
            let mut fs = Store::new();
            assert!(fs.snapshot(Arc::new(tar[..end].to_vec()), 0).is_err());
            assert!(fs.file("/short").is_err());
        }
    }

    #[test]
    fn skipping_a_corpus_consumes_payload_padding_and_only_the_named_top_level_tree() {
        let mut tar = Vec::new();
        add(&mut tar, "servo-hash/tests/wpt/big", &vec![7; 70_003]);
        add(&mut tar, "servo-hash/components/tests/unit.rs", b"cargo");
        add(&mut tar, "servo-hash/tests-extra/index", b"kept");
        let mut fs = Store::new();
        fs.tar_tree(&tar[..], Some(("servo-hash", "tests")))
            .unwrap();
        assert_eq!(fs.file("/servo-hash/tests/wpt/big"), Err(2));
        assert_eq!(
            fs.file("/servo-hash/components/tests/unit.rs")
                .unwrap()
                .as_slice(),
            b"cargo"
        );
        assert_eq!(
            fs.file("/servo-hash/tests-extra/index").unwrap().as_slice(),
            b"kept"
        );
        let mut other = Store::new();
        other.tar(&tar[..]).unwrap();
        assert_eq!(
            other.file("/servo-hash/tests/wpt/big").unwrap().len(),
            70_003
        );
    }

    #[test]
    fn pinned_source_scope_rejects_foreign_roots_traversal_and_truncated_skips() {
        for name in ["other/src", "servo/tests/../x", "/servo/tests/file"] {
            let mut tar = Vec::new();
            add(&mut tar, "servo/index", b"ok");
            add(&mut tar, name, b"wrong");
            assert!(
                Store::new()
                    .tar_tree(&tar[..], Some(("servo", "tests")))
                    .is_err()
            );
        }
        let mut tar = Vec::new();
        add(&mut tar, "servo/index", b"ok");
        add(&mut tar, "servo/tests/x", b"partial");
        tar.pop();
        assert!(
            Store::new()
                .tar_tree(&tar[..], Some(("servo", "tests")))
                .is_err()
        );
    }

    #[test]
    fn guest_paths_keep_the_root_and_apply_both_byte_limits() {
        assert_eq!(path("/a", ""), Err(2));
        assert_eq!(path("/a", "b\0c"), Err(36));
        assert_eq!(path("/a//./b", "../../..").unwrap(), "/");
        assert_eq!(path("/Работа/图", "../файл").unwrap(), "/Работа/файл");
        assert_eq!(path("/ignored", "/x//y/.././z/").unwrap(), "/x/z");
        let full = format!("/{}", "a".repeat(4095));
        assert_eq!(path("/", &full).unwrap(), full);
        assert_eq!(path(&full, "x/..").unwrap(), full);
        assert_eq!(path(&full, "x"), Err(36));
        assert_eq!(path(&full, "../x").unwrap(), "/x");
        assert_eq!(path("/", &"é".repeat(2048)), Err(36));
        assert_eq!(path("/", &"/".repeat(4097)), Err(36));
    }

    #[test]
    fn links_check_the_raw_suffix_and_stop_at_the_mounted_tree() {
        let mut s = Store::new();
        s.links.insert("/root-link".into(), "/".into());
        s.links.insert("/view".into(), "/home/user".into());
        s.links.insert("/home/user/leaf".into(), "/private".into());
        assert_eq!(s.resolve("/root-link/a/../../b").unwrap(), "/b");
        assert_eq!(s.resolve("/view/leaf").unwrap(), "/private");
        let name = s.resolve_until("/view/leaf", |p| p.starts_with("/home/user/"));
        assert_eq!(name.unwrap(), "/home/user/leaf");
        s.links.insert("/l".into(), format!("/{}", "x".repeat(4093)));
        assert_eq!(s.resolve("/l/x").unwrap().len(), 4096);
        assert_eq!(s.resolve("/l/./"), Err(36));
        assert_eq!(s.resolve("/l/\0"), Err(36));
    }

    #[test]
    fn links_at_any_component_stay_in_the_guest_root() {
        let mut s = Store::new();
        s.insert("/lib/file", vec![3]);
        s.links.insert("/usr/lib64".into(), "../../../lib".into());
        assert_eq!(s.file("/usr/lib64/file").unwrap().as_slice(), &[3]);
        s.links.insert("/loop".into(), "/loop".into());
        assert_eq!(s.file("/loop"), Err(40));
        assert_eq!(path("/usr/bin", "../../etc/./group").unwrap(), "/etc/group");
        assert_eq!(path("/usr/bin", "/etc//./group").unwrap(), "/etc/group");
    }
}
