//! Immutable data local to one selected source. A boot file name is never
//! resolved from guest input. Only the exact descriptors from the catalog
//! can be rebound when entering the selected program's private root.
use super::{BAD, DesktopFile, IO, MAX_COPY, Member, Reader, Store, owner};
use crate::{memory::Result, store::parent};
use alloc::{format, rc::Rc, string::String, sync::Arc, vec::Vec};
use core::{cell::{Cell, OnceCell}, ops::Range};
use orbita_fs::{AccessRequest, FileSource, InodeId, MemoryVolume};

#[cfg(any(feature = "source-resource-reuse", all(feature = "source-origin", not(feature = "tools"))))]
mod reuse;
#[cfg(feature = "source-resource-stats")]
mod stats;
#[cfg(feature = "source-tools")]
pub(crate) mod tools;
#[cfg(feature = "source-tools")]
use alloc::boxed::Box;

#[cfg(feature = "source-origin")]
mod origin;

const DENIED: i32 = 13;
const MAX_DATA: usize = 32 << 20;
const MAX_SET: usize = 96 << 20;

pub(crate) fn main_path(path: &str) -> bool {
    path.strip_prefix("/opt/").and_then(|s| s.split_once('/'))
        .is_some_and(|(folder, name)| folder == name && super::delivery_name(name))
}

fn valid_name(owner: &str, relative: &str) -> bool {
    fn component(part: &str) -> bool {
        (1..=96).contains(&part.len()) && !part.starts_with(['.', '-']) && !part.ends_with('.')
            && part.bytes().all(|c| c.is_ascii_alphanumeric() || b"_+.-".contains(&c))
    }
    let (first, name) = relative.split_once('/').unwrap_or((relative, relative));
    component(first) && component(name) && !first.eq_ignore_ascii_case(owner)
        && name.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(ext.to_ascii_lowercase().as_str(), "conf" | "ini" | "json" | "txt"
                | "pak" | "dat" | "bin" | "png" | "jpg" | "jpeg" | "webp" | "ico" | "ttf" | "otf")
        })
}

struct Input {
    disk: String,
    guest: String,
    source: Arc<dyn FileSource>,
    len: usize,
    inode: InodeId,
}

impl Input {
    fn bind(
        fs: &MemoryVolume, uid: u32, disk: String, guest: String,
        source: Arc<dyn FileSource>, execute: bool,
    ) -> Result<Self> {
        let inode = fs.metadata_literal_file(&disk).map_err(|_| DENIED)?.inode;
        let len = source.range_len().ok_or(DENIED)?;
        let input = Self { disk, guest, source, len, inode };
        input.check(fs, uid, execute)?;
        Ok(input)
    }

    fn current(&self) -> bool {
        self.source.range_len() == Some(self.len) && !self.source.range_failed()
    }

    fn check(&self, fs: &MemoryVolume, uid: u32, execute: bool) -> Result<()> {
        let path = &self.disk;
        let meta = fs.metadata_literal_file(path).map_err(|_| DENIED)?;
        // The normal programs directory also contains unrelated executables.
        // Every private subdirectory must remain frozen and root-owned.
        if !execute || parent(path) != "/programs" {
            let mut folder = parent(path);
            while folder != "/programs" {
                let dir = fs.stat_path_nofollow(folder).map_err(|_| DENIED)?;
                if folder == "/" || !dir.is_directory() || dir.uid != 0 || dir.gid != 0
                    || dir.permissions.0 != 0o555
                {
                    return Err(DENIED);
                }
                folder = parent(folder);
            }
        }
        let caps = fs.capability_sets_path(path).map_err(|_| DENIED)?;
        if meta.inode != self.inode || meta.uid != 0 || meta.gid != 0
            || meta.permissions.0 != if execute { 0o555 } else { 0o444 }
            || caps.permitted != 0 || caps.inheritable != 0 || caps.effective
            || meta.size_bytes != self.len as u64 || !self.current()
            || !Arc::ptr_eq(&self.source, &fs.file_source(path).map_err(|_| DENIED)?)
        {
            return Err(DENIED);
        }
        fs.check_access_path(path, uid, uid, AccessRequest { execute, ..AccessRequest::READ })
            .map_err(|_| DENIED)
    }
}

// This plan survives scheduling, but contains no pointer into a live volume
// and no body bytes. The source root owner is bound only in install().
pub(crate) struct Plan {
    uid: u32,
    epoch: (usize, u64),
    main: Input,
    files: Vec<Input>,
    #[cfg(feature = "source-origin")]
    origin: Option<Input>,
    #[cfg(feature = "source-origin-addon")]
    addon: Option<Input>,
    #[cfg(feature = "source-tools")]
    tool: Option<Box<tools::Queued>>,
}

impl Plan {
    pub(crate) fn new(
        fs: &mut MemoryVolume, uid: u32, path: &str,
        files: Vec<(String, Arc<dyn FileSource>)>,
    ) -> Result<Self> {
        Self::collect(fs, uid, path, files, false)
    }

    fn collect(
        fs: &mut MemoryVolume, uid: u32, path: &str,
        files: Vec<(String, Arc<dyn FileSource>)>, allow_empty: bool,
    ) -> Result<Self> {
        Self::collect_with(fs, uid, path, files, allow_empty, valid_name)
    }

    fn collect_with(
        fs: &mut MemoryVolume, uid: u32, path: &str,
        files: Vec<(String, Arc<dyn FileSource>)>, allow_empty: bool,
        allowed: fn(&str, &str) -> bool,
    ) -> Result<Self> {
        use orbita_compat::native::image::source::selected_source;
        let source = selected_source(fs, uid, path).map_err(|_| DENIED)?;
        let owner = path.strip_prefix("/programs/").ok_or(DENIED)?;
        let root = format!("/opt/{owner}");
        let main = Input::bind(fs, uid, path.into(), format!("{root}/{owner}"), source, true)?;
        if (!allow_empty && files.is_empty()) || files.len() > 32 || !main_path(&main.guest) {
            return Err(DENIED);
        }
        let mut inputs = Vec::<Input>::new();
        inputs.try_reserve_exact(files.len()).map_err(|_| 12)?;
        let mut total = 0usize;
        for (relative, source) in files {
            if !allowed(owner, &relative) {
                return Err(DENIED);
            }
            let guest = format!("{root}/{relative}");
            let disk = format!("/programs/.{owner}.files/{relative}");
            let input = Input::bind(fs, uid, disk, guest, source, false)?;
            total = total.checked_add(input.len).ok_or(DENIED)?;
            if !(1..=MAX_DATA).contains(&input.len) || total > MAX_SET
                || inputs.iter().any(|old| {
                    old.guest.eq_ignore_ascii_case(&input.guest)
                        || parent(&old.guest).eq_ignore_ascii_case(&input.guest)
                        || parent(&input.guest).eq_ignore_ascii_case(&old.guest)
                        || (parent(&old.guest) != parent(&input.guest)
                            && parent(&old.guest).eq_ignore_ascii_case(parent(&input.guest)))
                })
            {
                return Err(DENIED);
            }
            inputs.push(input);
        }
        Ok(Self {
            uid, epoch: fs.desktop_epoch(), main, files: inputs,
            #[cfg(feature = "source-tools")]
            tool: None,
            #[cfg(feature = "source-origin")]
            origin: None,
            #[cfg(feature = "source-origin-addon")]
            addon: None,
        })
    }

    pub(crate) fn path(&self) -> &str {
        &self.main.guest
    }

    pub(crate) fn install(self, store: &mut Store) -> core::result::Result<(), &'static str> {
        if !store.has_file(self.path()) || store.resources.is_some() || store.resolve(self.path()).ok().as_deref() != Some(self.path()) {
            return Err(BAD);
        }
        let root = owner().filter(|r| *r != 0).ok_or(BAD)?;
        let mut readers = Vec::new();
        readers.try_reserve_exact(self.files.len()).map_err(|_| BAD)?;
        for dir in ["/opt", parent(self.path())] {
            if store.has_file(dir) || store.links.contains_key(dir) {
                return Err(BAD);
            }
            store.mkdir_all(dir);
            store.modes.insert(dir.into(), 0o555);
        }
        #[cfg(feature = "source-origin")]
        let mut origin = self.origin.as_ref().map(|module| {
            origin::install(
                store, &self.main, module,
                #[cfg(feature = "source-origin-addon")] self.addon.as_ref(),
            )
        }).transpose()?;
        for input in &self.files {
            let path = input.guest.as_str();
            let dir = parent(path);
            if !input.current() || store.has_file(path) || store.dirs.contains(path)
                || store.links.contains_key(path) || store.has_file(dir) || store.links.contains_key(dir)
            {
                return Err(BAD);
            }
            store.mkdir_all(dir);
            store.modes.insert(dir.into(), 0o555);
            let reader = Rc::new(Data {
                file: DesktopFile {
                    source: input.source.clone(), len: input.len, root,
                    failed: Cell::new(false), scratch: Cell::default(),
                    #[cfg(feature = "source-tcp-reuse")]
                    startup: None,
                },
                header: OnceCell::new(),
                #[cfg(feature = "source-origin")]
                archive: if path == origin::ARCHIVE_GUEST {
                    Some(Archive {
                        authority: origin.clone().ok_or(BAD)?,
                        bytes: OnceCell::new(),
                    })
                } else { None },
                #[cfg(feature = "source-resource-reuse")]
                mapped: OnceCell::new(),
                #[cfg(feature = "source-outcome")]
                counts: Cell::new([0; 3]),
                #[cfg(feature = "source-resource-stats")]
                maps: Cell::default(),
            });
            // A script descriptor holds the module reader, which holds the
            // owner. Keep a single health check for this entire chain, even
            // if the application closes all of its open descriptors.
            #[cfg(feature = "source-origin")]
            if reader.archive.is_some() { origin = Some(reader.clone()); }
            let member = Member::new(path.into(), input.len, reader.clone());
            store.pending.files.insert(path.into(), Rc::new(member));
            store.modes.insert(path.into(), 0o444);
            readers.push(reader);
        }
        #[cfg(feature = "source-tools")]
        let tool = self.tool.as_ref().map(|t| t.install(store)).transpose()?;
        #[cfg(feature = "source-origin")]
        if let Some(authority) = &origin {
            store.pending.origin = Some(authority.clone());
        }
        #[cfg(all(feature = "source-origin-addon", feature = "source-key-proof", not(feature = "tools")))]
        let addon_receipt = self.addon.as_ref().map(|input| {
            let member = store.pending.files.get(&input.guest).ok_or(BAD)?;
            Ok::<_, &'static str>((member.clone(), Cell::new(false)))
        }).transpose()?;
        store.resources = Some(Rc::new(Bound {
            #[cfg(all(feature = "source-origin-addon", feature = "source-key-proof", not(feature = "tools")))]
            addon_receipt,
            plan: self, readers,
            #[cfg(feature = "source-origin")]
            origin,
            #[cfg(feature = "source-tools")]
            tool,
        }));
        Ok(())
    }
}

// Opening the exact script archive authenticates all of its bytes together.
// Keep the original owner and module authority live on existing descriptors.
#[cfg(feature = "source-origin")]
struct Archive {
    authority: Rc<dyn Reader>,
    bytes: OnceCell<crate::store::Bytes>,
}

// No deferred file can be promoted to a mutable file, a command, an
// interpreter or a library. Ordinary data retains its first page until
// a complete read-only mmap requests the rest.
struct Data {
    file: DesktopFile,
    header: OnceCell<Vec<u8>>,
    #[cfg(feature = "source-origin")]
    archive: Option<Archive>,
    #[cfg(feature = "source-resource-reuse")]
    mapped: OnceCell<crate::store::Bytes>,
    // Completed open calls and positive logical bytes supplied to read
    // and map requests. The admission probe above is not a client read.
    #[cfg(feature = "source-outcome")]
    counts: Cell<[u64; 3]>,
    #[cfg(feature = "source-resource-stats")]
    maps: Cell<stats::Maps>,
}

impl Data {
    #[cfg(feature = "source-outcome")]
    fn count(&self, index: usize, value: u64) {
        let mut values = self.counts.get();
        values[index] = values[index].saturating_add(value);
        self.counts.set(values);
    }

    fn checked_bytes(&self) -> Option<&[u8]> {
        #[cfg(feature = "source-origin")]
        if let Some(archive) = &self.archive {
            return archive.bytes.get().map(|bytes| &bytes[..]);
        }
        self.header.get().map(Vec::as_slice)
    }

    fn open(&self) -> Result<()> {
        if !self.authorized() { return Err(IO); }
        #[cfg(feature = "source-origin")]
        if let Some(archive) = &self.archive {
            if archive.bytes.get().is_none() {
                let bytes = origin::archive(&self.file)?;
                if !self.authorized() { return Err(IO); }
                #[cfg(feature = "source-resource-reuse")]
                self.mapped.set(bytes.clone()).map_err(|_| IO)?;
                archive.bytes.set(bytes).map_err(|_| IO)?;
            }
            return Ok(());
        }
        if self.header.get().is_none() {
            let head = self.file.copy(0..self.file.len().min(4096))?;
            if head.starts_with(b"\x7fELF") || head.starts_with(b"MZ")
                || head.starts_with(b"#!") || head.starts_with(b"ORBIMG")
            {
                self.file.failed.set(true);
                return Err(DENIED);
            }
            self.header.set(head).map_err(|_| IO)?;
        }
        Ok(())
    }
}

impl Reader for Data {
    fn failed(&self) -> bool {
        #[cfg(feature = "source-origin")]
        if self.archive.as_ref().is_some_and(|a| a.authority.failed()) {
            self.file.failed.set(true);
        }
        self.file.failed()
    }

    fn authorized(&self) -> bool {
        #[cfg(feature = "source-origin")]
        if self.archive.as_ref().is_some_and(|a| !a.authority.authorized()) {
            self.file.failed.set(true);
        }
        self.file.authorized()
    }
    fn allows_full(&self) -> bool { false }

    fn load(&self, _: &str, range: Range<usize>, rights: Option<u32>) -> Result<Option<Vec<u8>>> {
        if !self.authorized() || range.start > range.end || range.end > self.file.len()
            || (rights.is_none() && range.len() > MAX_COPY) || !matches!(rights, None | Some(1))
        {
            return Err(DENIED);
        }
        let header = self.checked_bytes().ok_or(DENIED)?;
        let mut out = Vec::new();
        out.try_reserve_exact(range.len()).map_err(|_| 12)?;
        out.resize(range.len(), 0);
        let cached = header.len().saturating_sub(range.start).min(range.len());
        if cached != 0 {
            out[..cached].copy_from_slice(&header[range.start..range.start + cached]);
        }
        self.file.read(range.start + cached, &mut out[cached..])?;
        #[cfg(feature = "source-resource-stats")]
        if rights == Some(1) && !range.is_empty() {
            self.mapping(range.len(), range.len() - cached);
        }
        #[cfg(feature = "source-outcome")]
        if !range.is_empty() {
            self.count(if rights.is_some() { 2 } else { 1 }, range.len() as u64);
        }
        Ok(Some(out))
    }
}

pub(crate) struct Bound {
    // Preserve the original immutable member even after promotion. Its
    // cached allocation identifies the mapped bytes without a name lookup.
    #[cfg(all(feature = "source-origin-addon", feature = "source-key-proof", not(feature = "tools")))]
    addon_receipt: Option<(Rc<Member>, Cell<bool>)>,
    plan: Plan,
    readers: Vec<Rc<Data>>,
    #[cfg(feature = "source-origin")]
    origin: Option<Rc<dyn Reader>>,
    #[cfg(feature = "source-tools")]
    tool: Option<tools::Installed>,
}

pub(crate) enum Access<'a> {
    Volume(&'a MemoryVolume),
    // A live, exclusive folder grant cannot access /programs. Validate all
    // descriptors immediately before lending that grant for this turn only.
    Granted,
}

impl Bound {
    #[cfg(feature = "source-outcome")]
    pub(crate) fn opened(&self, path: &str) {
        if path.starts_with("/opt/")
            && let Some(i) = self.plan.files.iter().position(|item| item.guest == path)
        {
            self.readers[i].count(0, 1);
        }
    }

    // Read only the existing delivery counters. Do not open the archive,
    // authenticate another byte or advance a user descriptor.
    #[cfg(all(feature = "source-key-proof", feature = "source-origin", not(feature = "tools")))]
    pub(crate) fn archive_counts(&self) -> [u64; 3] {
        self.readers.iter().find(|data| data.archive.is_some())
            .map_or([0; 3], |data| data.counts.get())
    }

    #[cfg(feature = "source-outcome")]
    pub(crate) fn counts(&self) -> [u64; 5] {
        let mut sum = [0u64; 5];
        for reader in &self.readers {
            let [opens, read, mapped] = reader.counts.get();
            sum[0] += u64::from(opens > 0);
            sum[1] += u64::from(read > 0 || mapped > 0);
            for (total, n) in sum[2..].iter_mut().zip([opens, read, mapped]) {
                *total = total.saturating_add(n);
            }
        }
        sum
    }

    pub(crate) fn root(&self) -> &str {
        parent(self.plan.path())
    }

    pub(crate) fn protects(&self, key: &str) -> bool {
        key == "/opt" || key == self.root()
            || key.strip_prefix(self.root()).is_some_and(|tail| tail.starts_with('/'))
    }

    pub(crate) fn data(&self, key: &str) -> bool {
        key.starts_with("/opt/") && self.plan.files.iter().any(|item| item.guest == key)
    }

    #[cfg(feature = "source-reexec")]
    pub(crate) fn owns_main(&self, key: &str, source: &Arc<dyn FileSource>) -> bool {
        self.plan.path() == key && Arc::ptr_eq(source, &self.plan.main.source)
    }

    fn check_main(&self, fs: &MemoryVolume) -> Result<()> {
        if fs.desktop_epoch() != self.plan.epoch { return Err(DENIED); }
        self.plan.main.check(fs, self.plan.uid, true)
    }

    pub(crate) fn uid(&self) -> u32 { self.plan.uid }

    pub(crate) fn grant(&self, fs: &MemoryVolume) -> Result<()> {
        #[cfg(feature = "source-tools")]
        self.tool_grant(fs)?;
        #[cfg(not(feature = "source-tools"))]
        self.check_main(fs)?;
        #[cfg(feature = "source-origin")]
        if let Some(module) = &self.plan.origin {
            module.check(fs, self.plan.uid, false)?;
            #[cfg(feature = "source-origin-addon")]
            if let Some(addon) = &self.plan.addon { addon.check(fs, self.plan.uid, false)?; }
            if !self.origin.as_ref().is_some_and(|source| source.authorized()) {
                return Err(DENIED);
            }
        }
        for item in &self.plan.files {
            item.check(fs, self.plan.uid, false)?;
        }
        Ok(())
    }

    pub(crate) fn open(
        &self, access: Option<&Access<'_>>, raw: &str, path: &str, key: &str, flags: u64,
    ) -> Result<()> {
        if !self.protects(key) { return Ok(()); }
        if flags & (3 | 64 | 512 | 1024 | 0x40_0000) != 0 {
            return Err(DENIED);
        }
        let direct_exe = raw == "/proc/self/exe" && path == raw && key == self.plan.path();
        #[cfg(feature = "source-tools")]
        let direct_exe = direct_exe || (raw == "/proc/self/exe" && path == raw && self.is_tool(key));
        let literal = raw.strip_prefix("./").unwrap_or(raw);
        if !direct_exe && (path != key
            || raw.starts_with('/') && raw != key
            || raw != "." && literal.split('/').any(|part| matches!(part, "." | ".."))
            || literal.contains("//"))
        {
            return Err(DENIED);
        }
        let access = access.ok_or(DENIED)?;
        if let Access::Volume(fs) = access {
            self.check_main(fs)?;
        }
        if !self.plan.main.current() { return Err(DENIED); }
        #[cfg(feature = "source-tools")]
        self.tool_open(key, access)?;
        #[cfg(feature = "source-origin")]
        if let Some(module) = &self.plan.origin {
            if let Access::Volume(fs) = access {
                module.check(fs, self.plan.uid, false)?;
                #[cfg(feature = "source-origin-addon")]
                if let Some(addon) = &self.plan.addon { addon.check(fs, self.plan.uid, false)?; }
            }
            if !module.current() || !self.origin.as_ref().is_some_and(|source| source.authorized()) {
                return Err(DENIED);
            }
        }
        if let Some(i) = self.plan.files.iter().position(|item| item.guest == key) {
            let item = &self.plan.files[i];
            if let Access::Volume(fs) = access {
                item.check(fs, self.plan.uid, false)?;
            }
            if !item.current() { return Err(DENIED); }
            if flags & 0x20_0000 == 0 {
                self.readers[i].open()?;
            }
        }
        Ok(())
    }
}
