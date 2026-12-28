//! Explicitly selected, single-owner launch over a pinned sector source.
//! The primary, interpreter and ordinary files are complete before entry.
//! Other programs and libraries remain typed, fallible handles, never
//! partial file contents. The full-volume mount policy is independent.
use super::{BLOCK, Result, Telegram, TelegramDirectory, TelegramSectors, retained::Recent};
use crate::memory::PAGE;
use crate::profile::{COMMAND, FONTS, Kind, PRIMARY};
use crate::runtime::wayland::Desktop;
use crate::store::{
    Store, parent,
    pending::{Member, Reader},
};
use alloc::{rc::Rc, string::String, vec::Vec};
use core::{
    cell::{Cell, RefCell},
    ops::Range,
};

type Checked<T> = core::result::Result<T, String>;

/// Cumulative reads issued to a single file-relative sector device.
/// A clone holds counters only, without retaining the device or its buffers.
#[derive(Default, Clone)]
pub struct LibraryTraffic(Rc<Cell<(u64, u64)>>);

impl LibraryTraffic {
    /// Return the number of sector requests and the requested bytes, including
    /// padding, the authenticated table, and repeated reads.
    pub fn reads(&self) -> (u64, u64) {
        self.0.get()
    }
}

struct Counted<R>(R, LibraryTraffic);

impl<R: TelegramSectors> TelegramSectors for Counted<R> {
    fn active(&self) -> bool {
        self.0.active()
    }

    fn file_len(&mut self) -> Result<u64> {
        self.0.file_len()
    }

    fn read_sectors(&mut self, offset: u64, dst: &mut [u8]) -> Result<usize> {
        if !self.0.active() {
            return Err("inactive profile owner");
        }
        let (reads, bytes) = self.1.reads();
        self.1.0.set((
            reads.saturating_add(1),
            bytes.saturating_add(dst.len() as u64),
        ));
        let n = self.0.read_sectors(offset, dst)?;
        self.0.active().then_some(n).ok_or("inactive profile owner")
    }
}

struct Owner<R>(RefCell<TelegramDirectory<Counted<R>>>);

impl<R: TelegramSectors> Reader for Owner<R> {
    fn failed(&self) -> bool {
        self.0
            .try_borrow()
            .map_or(true, |d| d.window.failed.is_some())
    }

    fn authorized(&self) -> bool {
        let Ok(mut dir) = self.0.try_borrow_mut() else {
            return false;
        };
        if !dir.window.disk.active() {
            dir.window.failed = Some("inactive profile owner");
        }
        dir.window.failed.is_none()
    }

    fn load(
        &self,
        name: &str,
        range: Range<usize>,
        rights: Option<u32>,
    ) -> crate::memory::Result<Option<Vec<u8>>> {
        if !self.authorized() {
            return Err(5);
        }
        let mut dir = self.0.try_borrow_mut().map_err(|_| 5)?;
        let member = dir.index.file(name).map_err(|_| 5)?;
        if range.start > range.end || range.end > member.len() {
            return Err(5);
        }
        if let Some(prot) = rights {
            let pages = range.start as u64..range.end as u64;
            if !matches!(prot, 1 | 5)
                || pages.is_empty()
                || !pages.start.is_multiple_of(PAGE)
                || !pages.end.is_multiple_of(PAGE)
                || !dir.libraries.exact_file(member.start, &pages, prot)
            {
                return Ok(None);
            }
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(range.len()).map_err(|_| 12)?;
        let mut pos = range.start;
        while pos < range.end {
            let end = range.end.min(pos + BLOCK);
            let data = if let Some(prot) = rights {
                dir.library_file_pages(name, pos as u64..end as u64, prot)
            } else {
                dir.span(name, pos..end)
            }
            .map_err(|_| 5)?;
            bytes.extend_from_slice(&data);
            pos = end;
        }
        Ok(Some(bytes))
    }
}

/// A bounded, cooperative read of the original Telegram package. The
/// source and pending files are private to one desktop session. Dropping
/// an unfinished read never publishes a partially populated file.
pub struct LibraryLaunch<R> {
    dir: TelegramDirectory<Counted<R>>,
    fs: Store,
    eager: Vec<(String, Range<usize>)>,
    pending: Vec<(String, usize)>,
    current: Vec<u8>,
    total: usize,
    completed: usize,
    saved: Option<Recent>,
    traffic: LibraryTraffic,
}

impl<R: TelegramSectors + Send + 'static> LibraryLaunch<R> {
    /// Authenticate the pinned table, directory, and all image plans.
    /// Keep a bounded window of blocks requested by this session only.
    pub fn open(disk: R) -> Checked<Self> {
        let traffic = LibraryTraffic::default();
        let (mut dir, inventory) =
            TelegramDirectory::open_for_pages(Counted(disk, traffic.clone()), 256)?;
        if inventory != (4, 384) {
            return Err("unexpected desktop inventory".into());
        }
        let main = dir.index.file(COMMAND)?;
        let loader = dir.check_program(COMMAND)?.ok_or("desktop interpreter")?;
        let ld = dir.index.file(&loader)?;
        if main.start != PRIMARY || main.len() != 279_234_536 || ld == main {
            return Err("unexpected primary extent".into());
        }
        let mut fs = Store::new();
        for d in &dir.index.dirs {
            fs.mkdir_all(d);
        }
        for (key, dest) in &dir.index.links {
            fs.mkdir_all(parent(key));
            fs.files.remove(key);
            fs.links.insert(key.clone(), dest.clone());
        }
        let mut eager = Vec::new();
        let mut pending = Vec::new();
        eager
            .try_reserve_exact(dir.index.files.len())
            .map_err(|_| "file list")?;
        pending.try_reserve_exact(386).map_err(|_| "file list")?;
        for (key, file) in &dir.index.files {
            if dir.index.file(key)? != *file {
                return Err("ambiguous archive member".into());
            }
            let prefix = dir.window.span(file.start..file.end.min(file.start + 8))?;
            let kind = Telegram::kind(&prefix)?;
            if *file != main && *file != ld && matches!(kind, Kind::Library | Kind::Program) {
                if fs.files.contains_key(key) || crate::store::is_kernel_tree(key) {
                    return Err("shadowed deferred member".into());
                }
                fs.mkdir_all(parent(key));
                pending.push((key.clone(), file.len()));
            } else {
                eager.push((key.clone(), file.clone()));
            }
        }
        if pending.len() != 386 {
            return Err("incomplete desktop member set".into());
        }
        // Read complete files in physical order. The large executable is
        // last so its sequential reads need not evict library metadata.
        eager.sort_unstable_by_key(|(_, file)| {
            (file.start != PRIMARY, core::cmp::Reverse(file.start))
        });
        Ok(Self {
            total: eager.iter().map(|(_, range)| range.len()).sum(),
            completed: 0,
            dir,
            fs,
            eager,
            pending,
            current: Vec::new(),
            saved: None,
            traffic,
        })
    }

    /// Percentage of the bytes required before mapping the main executable.
    /// It does not include future library requests.
    pub fn progress(&self) -> u8 {
        ((self.completed as u64 * 100) / self.total as u64) as u8
    }

    /// Request no more than one new authenticated payload block per call.
    /// Return true only after every eager member has been completed.
    pub fn step(&mut self) -> Result<bool> {
        if let Some(reason) = self.dir.window.failed {
            return Err(reason);
        }
        if !self.dir.window.disk.active() {
            self.dir.window.failed = Some("inactive profile owner");
            return Err("inactive profile owner");
        }
        let Some((_, file)) = self.eager.last() else {
            return Ok(true);
        };
        if self.current.is_empty() {
            self.current
                .try_reserve_exact(file.len())
                .map_err(|_| "member allocation")?;
            if file.start == PRIMARY {
                self.saved = self.dir.window.spare.take();
            }
        }
        let begin = file.start + self.current.len();
        let end = file.end.min(begin + (BLOCK - begin % BLOCK));
        self.current
            .extend_from_slice(&self.dir.window.span(begin..end)?);
        self.completed += end - begin;
        if end == file.end {
            let (key, _) = self.eager.pop().ok_or("member state")?;
            self.fs.insert(&key, core::mem::take(&mut self.current));
            if let Some(cache) = self.saved.take() {
                self.dir.window.spare = Some(cache);
            }
        }
        Ok(self.eager.is_empty())
    }

    /// The fixed PNG is checked independently, even after loading the
    /// entire main program. There is no incomplete-program icon path.
    pub fn icon(&self) -> Option<&[u8]> {
        Telegram::checked_icon(self.fs.files.get(COMMAND)?)
    }

    /// Observe the same file-relative sector counters before and after entry.
    pub fn traffic(&self) -> LibraryTraffic {
        self.traffic.clone()
    }

    fn finish(mut self) -> Checked<Store> {
        if !self.dir.window.disk.active()
            || !self.eager.is_empty()
            || self.dir.window.failed.is_some()
            || self.icon().is_none()
        {
            return Err("incomplete verified desktop".into());
        }
        let reader: Rc<dyn Reader> = Rc::new(Owner(RefCell::new(self.dir)));
        self.fs.pending.owner = Some(reader.clone());
        for (name, len) in self.pending {
            let file = Member::new(name.clone(), len, reader.clone());
            self.fs.pending.files.insert(name, Rc::new(file));
        }
        self.fs.insert("/etc/fonts/fonts.conf", FONTS.to_vec());
        self.fs.mkdir_all("/tmp/fontconfig");
        Ok(self.fs)
    }

    /// Transfer ownership directly to the desktop loader. No partially
    /// verified volume or pending filesystem is returned to a caller.
    pub fn launch(self, dial: Option<crate::kernel::tcp::Connect>) -> Checked<Desktop<'static>> {
        let fs = self.finish()?;
        let argv = [COMMAND.into()];
        match dial {
            Some(connect) => Desktop::open_with_tcp(fs, &argv, true, connect),
            None => Desktop::open(fs, &argv, true),
        }
    }
}

#[cfg(all(test, not(target_os = "orbita")))]
impl<R: TelegramSectors + Send + 'static> LibraryLaunch<R> {
    pub(crate) fn test_mount(self) -> Checked<Store> {
        self.finish()
    }
}
