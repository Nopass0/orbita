//! Explicitly selected, single-owner launch over a pinned sector source.
//! The primary is complete before entry unless its immutable RX prefix
//! uses the separately selected native page-fault path.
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

#[cfg(all(feature = "demand-readonly", not(target_os = "orbita")))]
mod readonly;
#[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
mod cost;
#[cfg(all(feature = "demand-block", not(target_os = "orbita")))]
mod coverage;

type Checked<T> = core::result::Result<T, String>;

#[derive(Default, Clone, Copy)]
struct Reads {
    requests: u64,
    bytes: u64,
    wait_ns: u64,
    blocks: u64,
}

/// Cumulative reads issued to a single file-relative sector device.
/// A clone holds counters only, without retaining the device or its buffers.
#[derive(Default, Clone)]
pub struct LibraryTraffic(
    Rc<Cell<Reads>>,
    #[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
    Rc<Cell<(u64, u64, u64, u64)>>,
    #[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
    Rc<cost::Meter>,
    #[cfg(all(feature = "demand-readonly", not(target_os = "orbita")))]
    Rc<Cell<(u64, u64)>>,
    #[cfg(all(feature = "demand-window512", not(target_os = "orbita")))]
    Rc<Cell<(u64, u64, u64, u64)>>,
);

impl LibraryTraffic {
    #[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
    fn charge_primary(&self, before: u64) {
        let (pages, reads, fetches, bytes) = self.primary();
        let issued = self.reads().1.saturating_sub(before);
        self.1.set((pages, reads, fetches, bytes.saturating_add(issued)));
    }

    /// Current and peak block buffers, number returned at the first
    /// accepted frame and cumulative release time in microseconds.
    #[cfg(all(feature = "demand-window512", not(target_os = "orbita")))]
    pub fn window(&self) -> (u64, u64, u64, u64) {
        self.4.get()
    }

    #[cfg(all(feature = "demand-window512", not(target_os = "orbita")))]
    fn observe_window(&self, blocks: usize) {
        let (_, peak, released, elapsed) = self.window();
        let count = blocks as u64;
        self.4.set((count, peak.max(count), released, elapsed));
    }

    /// Committed primary pages, successful read and fetch faults, and
    /// sector bytes requested for the primary file after the eager suffix.
    /// The last value includes repeat reads and excludes hits in the window.
    #[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
    pub fn primary(&self) -> (u64, u64, u64, u64) {
        self.1.get()
    }

    /// Subset of primary pages from the non-executable R segment and
    /// the number populated by hardware data reads.
    #[cfg(all(feature = "demand-readonly", not(target_os = "orbita")))]
    pub fn readonly(&self) -> (u64, u64) {
        self.3.get()
    }

    /// Return the number of sector requests and the requested bytes, including
    /// padding, the authenticated table, and repeated reads.
    pub fn reads(&self) -> (u64, u64) {
        let r = self.0.get();
        (r.requests, r.bytes)
    }
}

struct Counted<R>(R, LibraryTraffic);

impl<R: TelegramSectors> TelegramSectors for Counted<R> {
    fn active(&self) -> bool {
        self.0.active()
    }

    #[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
    fn verified_block(&self, start: usize, bytes: usize, elapsed_ns: u64) {
        self.1.2.verified(start, bytes, elapsed_ns);
    }

    fn file_len(&mut self) -> Result<u64> {
        self.0.file_len()
    }

    fn read_sectors(&mut self, offset: u64, dst: &mut [u8]) -> Result<usize> {
        if !self.0.active() {
            return Err("inactive profile owner");
        }
        let mut reads = self.1.0.get();
        reads.requests = reads.requests.saturating_add(1);
        reads.bytes = reads.bytes.saturating_add(dst.len() as u64);
        let io = crate::time::Instant::now();
        let result = self.0.read_sectors(offset, dst);
        let elapsed_ns = io.elapsed().as_nanos() as u64;
        reads.wait_ns = reads.wait_ns.saturating_add(elapsed_ns);
        if let Ok(n) = result {
            reads.blocks = reads.blocks.saturating_add(n.div_ceil(super::SECTOR) as u64);
        }
        self.1.0.set(reads);
        let n = result?;
        #[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
        self.1.2.sectors(elapsed_ns);
        self.0.active().then_some(n).ok_or("inactive profile owner")
    }
}

#[cfg(all(feature = "demand-cluster", not(target_os = "orbita")))]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cluster {
    Single,
    Group,
    #[cfg(feature = "demand-block")]
    Block,
}

struct Owner<R>(
    RefCell<TelegramDirectory<Counted<R>>>,
    #[cfg(all(feature = "demand-cluster", not(target_os = "orbita")))]
    Cluster,
);

impl<R: TelegramSectors> Reader for Owner<R> {
    fn io_usage(&self) -> Option<(u64, u64)> {
        let r = self.0.try_borrow().ok()?.window.disk.1.0.get();
        Some((r.wait_ns, r.blocks))
    }

    #[cfg(all(feature = "demand-block", not(any(feature = "tools", target_os = "orbita"))))]
    fn use_full_block(&self) -> bool {
        self.1 == Cluster::Block
    }

    #[cfg(all(feature = "demand-cluster", not(target_os = "orbita")))]
    fn primary_block(&self, name: &str, offset: usize) -> Option<Range<usize>> {
        if self.1 == Cluster::Single || name != COMMAND {
            return None;
        }
        let dir = self.0.try_borrow().ok()?;
        let file = dir.index.file(name).ok()?;
        if file.start != PRIMARY || offset >= file.len() {
            return None;
        }
        let page = PAGE as usize;
        let at = file.start.checked_add(offset)?;
        let block = at - at % BLOCK;
        let start = block.saturating_sub(file.start).next_multiple_of(page);
        let end = block.checked_add(BLOCK)?.min(file.end) - file.start;
        let end = end - end % page;
        // A page split across two digest blocks remains a single-page read.
        (offset >= start && offset.checked_add(page)? <= end).then_some(start..end)
    }

    #[cfg(all(feature = "demand-window512", not(target_os = "orbita")))]
    fn finish_window(&self) -> bool {
        if !self.authorized() {
            return false;
        }
        let Ok(mut dir) = self.0.try_borrow_mut() else { return false };
        let Some(window) = dir.window.spare.as_mut() else { return false };
        let started = crate::time::Instant::now();
        let before = window.blocks();
        window.finish_first();
        let now = window.blocks();
        let traffic = &dir.window.disk.1;
        let (_, peak, released, elapsed) = traffic.window();
        traffic.4.set((
            now as u64,
            peak.max(before as u64),
            released.saturating_add((before - now) as u64),
            elapsed.saturating_add(started.elapsed().as_micros() as u64),
        ));
        true
    }

    fn failed(&self) -> bool {
        self.0
            .try_borrow()
            .map_or(true, |d| d.window.failed.is_some())
    }

    #[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
    fn installed_primary(&self, completed: crate::store::pending::Installed) {
        let hardware = completed.hardware;
        let dir = self.0.borrow();
        let counters = &dir.window.disk.1;
        #[cfg(all(feature = "demand-readonly", not(target_os = "orbita")))]
        if completed.rights == 1 {
            #[cfg(feature = "demand-block")]
            if let Some(bitmap) = counters.2.coverage.get() {
                bitmap.record(completed.first_page, completed.pages);
            }
            let (pages, reads) = counters.readonly();
            counters.3.set((pages.saturating_add(completed.pages), reads.saturating_add(u64::from(hardware == Some(4)))));
        }
        counters.2.published(completed);
        let (pages, reads, fetches, bytes) = counters.primary();
        counters.1.set((
            pages.saturating_add(completed.pages),
            reads.saturating_add(u64::from(hardware == Some(4))),
            fetches.saturating_add(u64::from(hardware == Some(20))),
            bytes,
        ));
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

    #[cfg(all(feature = "demand-borrow", not(any(feature = "tools", target_os = "orbita"))))]
    fn visit_primary(
        &self,
        name: &str,
        range: Range<usize>,
        install: &mut dyn FnMut(&[u8]) -> crate::memory::Result<u64>,
    ) -> crate::memory::Result<Option<u64>> {
        let limit = match self.1 {
            Cluster::Single => return Ok(None),
            Cluster::Group => 16 * PAGE as usize,
            #[cfg(feature = "demand-block")]
            Cluster::Block => BLOCK,
        };
        // The directory is immutable. Recheck the original member and
        // owner's health even if the requested block is already resident.
        let mut dir = self.0.try_borrow_mut().map_err(|_| 5)?;
        if !dir.window.disk.active() {
            dir.window.failed.get_or_insert("inactive profile owner");
        }
        if dir.window.failed.is_some() {
            return Err(5);
        }
        let page = PAGE as usize;
        let member = dir.index.file(name).map_err(|_| 5)?;
        if name != COMMAND
            || member.start != PRIMARY
            || range.is_empty()
            || range.end > member.len()
            || range.len() > limit
            // A straddling page needs two verified blocks. Never extend
            // such a read into a larger transaction or read a second block
            // just to obtain optional neighbours.
            || (range.len() > page
                && (member.start + range.start) % BLOCK + range.len() > BLOCK)
            || !(range.start | range.end).is_multiple_of(page)
        {
            return Err(5);
        }
        let before = dir.window.disk.1.reads().1;
        // Keep the window exclusively borrowed for the entire copy. span
        // lends bytes only inside a verified digest block. A split page
        // remains private until both blocks have passed their checks.
        let (result, joined) = {
            let len = range.len();
            let span = dir.span(name, range).map_err(|_| 5)?;
            let joined = matches!(span, alloc::borrow::Cow::Owned(_));
            if span.len() != len || (joined && len != page) {
                return Err(5);
            }
            (install(&span), joined)
        };
        let traffic = &dir.window.disk.1;
        traffic.charge_primary(before);
        #[cfg(feature = "demand-window512")]
        if let Some(window) = &dir.window.spare {
            traffic.observe_window(window.blocks());
        }
        let pages = result?;
        traffic.2.borrowed(pages, joined);
        Ok(Some(pages))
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
        #[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
        let before = dir.window.disk.1.reads().1;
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
        #[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
        if name == COMMAND {
            dir.window.disk.1.charge_primary(before);
        }
        #[cfg(all(feature = "demand-window512", not(target_os = "orbita")))]
        if let Some(window) = &dir.window.spare {
            dir.window.disk.1.observe_window(window.blocks());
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
    #[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
    primary: Option<(crate::image::Image, usize, Vec<u8>)>,
    #[cfg(all(feature = "demand-readonly", not(target_os = "orbita")))]
    extra: Option<readonly::Extra>,
    #[cfg(all(feature = "demand-cluster", not(target_os = "orbita")))]
    cluster: Cluster,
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
            #[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
            primary: None,
            #[cfg(all(feature = "demand-readonly", not(target_os = "orbita")))]
            extra: None,
            #[cfg(all(feature = "demand-cluster", not(target_os = "orbita")))]
            cluster: Cluster::Single,
            traffic,
        })
    }

    /// Select the direct, single-owner fault path for complete RX pages
    /// of the first ORBIMG3 segment. No other image may select this policy.
    #[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
    pub fn open_primary(disk: R) -> Checked<Self> {
        let mut launch = Self::open(disk)?;
        let (key, extent) = launch.eager.first_mut().ok_or("primary missing")?;
        if key != COMMAND || extent.start != PRIMARY
            || launch.fs.has_file(COMMAND) || launch.fs.resolve(COMMAND).map_err(|_| "primary alias")? != COMMAND
        {
            return Err("unexpected primary identity".into());
        }
        let image = launch.dir.window.read_program(extent.clone())?;
        let (text, _) = image.primary_text().ok_or("invalid primary text")?;
        if text.end >= extent.len() || image.text_range(0..text.end as u64) != Some(0..text.end) {
            return Err("invalid primary prefix".into());
        }
        extent.start += text.end;
        launch.total -= text.end;
        launch.primary = Some((image, text.end, Vec::new()));
        Ok(launch)
    }

    /// Publish nearby full pages only inside the same checked body block
    /// and VMA on an actual stopped user fault. No additional read-ahead.
    #[cfg(all(feature = "demand-cluster", not(target_os = "orbita")))]
    pub fn open_cluster(disk: R) -> Checked<Self> {
        let mut launch = Self::open_readonly(disk)?;
        launch.cluster = Cluster::Group;
        Ok(launch)
    }

    /// Allow an expanded window only within the memory released by
    /// deferring the R segment. Open the same source without any extra I/O.
    #[cfg(all(feature = "demand-window512", not(target_os = "orbita")))]
    pub fn open_window512(disk: R) -> Checked<Self> {
        let mut launch = Self::open_cluster(disk)?;
        let (image, origin, _) = launch.primary.as_ref().ok_or("missing primary")?;
        let (tail, data) = image.primary_data().ok_or("primary data")?;
        if data.end != *origin || launch.extra.is_none() {
            return Err("invalid cold window profile".into());
        }
        let saved = origin.checked_sub(tail.end)
            .and_then(|n| n.checked_sub(Telegram::icon_range().len()))
            .ok_or("cold window allowance")?;
        let used = launch.total.checked_add(launch.dir.window.table.len()).ok_or("cold window size")?;
        let window = launch.dir.window.spare.as_mut().ok_or("missing block window")?;
        if !window.extend_cold(saved, used) {
            return Err("cold window budget exceeded".into());
        }
        Ok(launch)
    }

    /// Allow an individual hardware miss to populate the remaining complete
    /// pages inside its digest, VMA and page table. No additional I/O or
    /// address-space reservation takes place when selecting the policy.
    #[cfg(all(feature = "demand-block", not(target_os = "orbita")))]
    pub fn open_block(disk: R) -> Checked<Self> {
        let mut launch = Self::open_window512(disk)?;
        let (image, _, _) = launch.primary.as_ref().ok_or("missing primary")?;
        let (_, data) = image.primary_data().ok_or("missing read-only data")?;
        let coverage = coverage::Coverage::new(data).ok_or("read-only coverage allocation")?;
        launch.traffic.2.coverage.set(coverage).map_err(|_| "duplicate coverage")?;
        launch.cluster = Cluster::Block;
        Ok(launch)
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
        #[cfg(all(feature = "demand-readonly", not(target_os = "orbita")))]
        if let Some(extra) = &mut self.extra
            && let Some(count) = extra.step(&mut self.dir.window)?
        {
            self.completed += count;
            return Ok(false);
        }
        let Some((key, file)) = self.eager.last() else {
            return Ok(true);
        };
        if self.current.is_empty() {
            self.current
                .try_reserve_exact(file.len())
                .map_err(|_| "member allocation")?;
            if key == COMMAND {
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
            if let Some(cache) = self.saved.take() {
                self.dir.window.spare = Some(cache);
            }
            let data = core::mem::take(&mut self.current);
            #[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
            if key == COMMAND && let Some((_, _, suffix)) = &mut self.primary {
                *suffix = data;
                return Ok(self.eager.is_empty());
            }
            self.fs.insert(&key, data);
        }
        Ok(self.eager.is_empty())
    }

    /// The fixed PNG must be fully read and independently authenticated.
    pub fn icon(&self) -> Option<&[u8]> {
        #[cfg(all(feature = "demand-readonly", not(target_os = "orbita")))]
        if let Some(extra) = &self.extra {
            return self.eager.is_empty().then(|| extra.icon()).flatten();
        }
        #[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
        if let Some((_, start, suffix)) = &self.primary {
            return Telegram::checked_icon_at(suffix, *start);
        }
        Telegram::checked_icon(self.fs.files.get(COMMAND)?)
    }

    /// Observe the same file-relative sector counters before and after entry.
    pub fn traffic(&self) -> LibraryTraffic {
        #[cfg(all(feature = "demand-window512", not(target_os = "orbita")))]
        if let Some(window) = self.dir.window.spare.as_ref().or(self.saved.as_ref()) {
            self.traffic.observe_window(window.blocks());
        }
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
        let reader: Rc<dyn Reader> = Rc::new(Owner(
            RefCell::new(self.dir),
            #[cfg(all(feature = "demand-cluster", not(target_os = "orbita")))]
            self.cluster,
        ));
        self.fs.pending.owner = Some(reader.clone());
        #[cfg(all(feature = "demand-primary", not(target_os = "orbita")))]
        if let Some((image, start, suffix)) = self.primary {
            if start.checked_add(suffix.len()) != Some(279_234_536) {
                return Err("incomplete primary suffix".into());
            }
            let file = Rc::new(Member::new(COMMAND.into(), start + suffix.len(), reader.clone()));
            self.fs.pending.files.insert(COMMAND.into(), file.clone());
            self.fs.pending.primary = Some(Rc::new(crate::store::pending::Primary {
                image, file, suffix,
                #[cfg(all(feature = "demand-readonly", not(target_os = "orbita")))]
                rx_tail: self.extra.map(|extra| extra.tail),
                #[cfg(not(feature = "demand-readonly"))]
                rx_tail: None,
            }));
        }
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

    /// Open the same verified file tree and deferred sector source with
    /// the selected offline data folder. Never mix this with a network grant.
    pub fn launch_in(
        self,
        folder: orbita_fs::DesktopGrant,
        volume: &mut orbita_fs::MemoryVolume,
    ) -> Checked<crate::runtime::wayland::ParkedDesktop> {
        crate::runtime::wayland::ParkedDesktop::telegram_in(self.finish()?, folder, volume)
    }
}

#[cfg(all(test, not(target_os = "orbita")))]
impl<R: TelegramSectors + Send + 'static> LibraryLaunch<R> {
    pub(crate) fn test_mount(self) -> Checked<Store> {
        self.finish()
    }
}
