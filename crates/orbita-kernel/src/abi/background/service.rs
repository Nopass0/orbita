//! Per-AP syscall state. Never borrow the BSP ABI, scheduler or RAM volume.
//! The dispatcher only sees a stopped process and its private mappings.
use super::*;
use alloc::sync::Arc;
use core::sync::atomic::{AtomicUsize, AtomicBool};
use orbita_abi::{nr, SyscallReq};
use orbita_ui::gfx::bitmap::BitmapWallpaper;

pub(super) struct Port {
    pub launch: Arc<Startup>,
    pub labels: Labels,
    pub workspace: bool,
    pub accepts_frame: bool,
    pub accepts_icon: bool,
    pub extended_input: bool,
    pub icon: Option<WindowIcon>,
    pub update: Option<Update>,
    pub count: u64,
    pub files: orbita_fs::WorkerFiles,
    pub write: Option<orbita_fs::PreparedWrite>,
}

pub(super) enum Update {
    Mount(NativeView),
    Frame(Arc<BitmapWallpaper>),
}

// One cell per logical worker. The BSP moves ownership into an empty cell
// before submission and takes it back after collect (or failed submission).
static PORTS: [Mutex<Option<Box<Port>>>; 8] = [const { Mutex::new(None) }; 8];
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
static REPORTED: AtomicBool = AtomicBool::new(false);
static FILES_ACTIVE: AtomicUsize = AtomicUsize::new(0);
static FILES_REPORTED: AtomicBool = AtomicBool::new(false);

pub(super) fn deliver(slot: usize, port: Box<Port>) {
    let mut cell = PORTS[slot].lock();
    debug_assert!(cell.is_none());
    *cell = Some(port);
}

pub(super) fn reclaim(slot: usize) -> Box<Port> {
    PORTS[slot].lock().take().expect("submitted service state")
}

impl Port {
    pub fn new(launch: &Startup) -> Self {
        Self { launch: Arc::new(launch.clone()), labels: Labels::default(), workspace: false, accepts_frame: false,
            accepts_icon: false, extended_input: false, icon: None, update: None, count: 0, files: Default::default(), write: None }
    }

    /// All user memory belongs exclusively to this stopped root. No
    /// references into that memory are retained after this call.
    unsafe fn request(&mut self, op: u64, r: SyscallReq) -> Option<u64> {
        let bytes = |address, len| {
            if !mapped_user_buffer(address, len) { return None; }
            // SAFETY: the worker owns the private mapping and checked the
            // entire byte range. No user thread is running in this root.
            Some(unsafe { core::slice::from_raw_parts(address as *const u8, len as usize) })
        };
        let text = |address, len| core::str::from_utf8(bytes(address, len)?).ok();
        let empty = r.a1 | r.a2 | r.a3 | r.a4 == 0;
        let result = match op {
            nr::PROCESS_ID => u64::from(self.launch.pid),
            nr::PROCESS_CPU_COUNT if empty => u64::from(smp_ap::online_workers()) + 1,
            nr::APPEARANCE_SNAPSHOT if empty => crate::appearance::wire(),
            nr::TIME_MS => monotonic_ms(),
            nr::FS_SIGNED_CAPS => nr::FS_SIGNED_V1,
            nr::FS_SEEK_CAPS => nr::FS_SEEK_V1,
            nr::FS_FD_CAPS => nr::FS_FD_V1,
            nr::FS_SEEK if r.a4 == 0 => self.files.seek(r.a1, r.a2 as i64, r.a3)?,
            nr::FS_FD_READ if r.a4 == 0 && r.a3 <= nr::FS_FD_READ_MAX => {
                if r.a3 != 0 && !mapped_user_buffer(r.a2, r.a3) { return None; }
                let source = self.files.read(r.a1, r.a3 as usize)?;
                if !source.is_empty() {
                    // SAFETY: bounds checked, private stopped process. The
                    // source version is pinned outside the user mapping.
                    unsafe { ptr::copy_nonoverlapping(source.as_ptr(), r.a2 as *mut u8, source.len()) };
                }
                source.len() as u64
            }
            nr::FS_FD_WRITE if !cfg!(feature = "live-usb") && r.a4 == 0
                && (1..=nr::FS_FD_WRITE_MAX).contains(&r.a3) => {
                self.write = self.files.prepare(r.a1, bytes(r.a2, r.a3)?);
                // Publish on collect. Conflicts use the regular dispatcher
                // with the original stopped frame and unchanged cursor.
                return None;
            }
            nr::PROCESS_START => {
                let data = match r.a1 {
                    0 => &self.launch.arguments,
                    1 => &self.launch.environment,
                    2 => &self.launch.cwd,
                    _ => return Some(u64::MAX),
                };
                let n = data.len() as u64;
                if r.a2 == 0 && r.a3 == 0 { return Some(n); }
                if r.a3 < n || !mapped_user_buffer(r.a2, n) { return Some(u64::MAX); }
                // SAFETY: private APP destination checked above. Source is kernel-owned.
                unsafe { ptr::copy_nonoverlapping(data.as_ptr(), r.a2 as *mut u8, data.len()) };
                n
            }
            nr::VIEW_SHOW if !self.workspace && r.a2 <= 512 * 1024 => {
                let view = NativeView::parse(bytes(r.a1, r.a2)?)?;
                self.update = Some(Update::Mount(view));
                0
            }
            // The mount can be in this same AP quantum. Keep artwork in a
            // separate slot so the next frame cannot overwrite it.
            nr::VIEW_ICON if !self.workspace && self.icon.is_none()
                && (self.accepts_icon || matches!(self.update, Some(Update::Mount(_))))
                && nr::view_icon_valid(r.a2, r.a3, r.a4) => {
                self.icon = Some(WindowIcon::parse(bytes(r.a1, r.a2)?)?);
                0
            }
            nr::VIEW_FRAME if self.accepts_frame => {
                // Another VIEW_FRAME can arrive within this same AP quantum,
                // before the BSP has had a chance to collect the first one.
                if self.workspace && self.update.is_some() { return Some(u64::MAX); }
                if super::frame_len(self.workspace, self.extended_input, r.a3, r.a4)? as u64 != r.a2 {
                    return Some(u64::MAX);
                }
                let image = super::copy_frame(self.workspace, self.extended_input, r.a3, r.a4, bytes(r.a1, r.a2)?)?;
                self.update = Some(Update::Frame(Arc::new(image)));
                0
            }
            nr::VIEW_PATCH if r.a3 == 0 && r.a4 == 0 && r.a2 <= PATCH_LIMIT as u64 => {
                self.labels.apply(bytes(r.a1, r.a2)?)?;
                0
            }
            nr::VIEW_TEXT if r.a2 <= 48 && r.a4 <= 256 => {
                if !self.labels.set(text(r.a1, r.a2)?, text(r.a3, r.a4)?) { return Some(u64::MAX); }
                0
            }
            _ => return None,
        };
        Some(result)
    }
}

/// Only installed on APs, under the private task's CR3. Fall through to
/// the legacy dispatcher for unsupported operations. Validation failures
/// of UI packets always reject them before a second parser can run.
pub(super) unsafe fn dispatch(slot: usize, owner: u32, op: u64, address: u64) -> Option<u64> {
    if !matches!(op, nr::PROCESS_ID | nr::PROCESS_CPU_COUNT | nr::PROCESS_START
        | nr::APPEARANCE_SNAPSHOT | nr::TIME_MS | nr::FS_SIGNED_CAPS | nr::FS_SEEK_CAPS
        | nr::FS_FD_CAPS | nr::FS_FD_READ | nr::FS_SEEK | nr::FS_FD_WRITE
        | nr::VIEW_SHOW | nr::VIEW_PATCH | nr::VIEW_TEXT | nr::VIEW_FRAME | nr::VIEW_ICON)
        || !mapped_user_buffer(address, core::mem::size_of::<SyscallReq>() as u64)
    {
        return None;
    }
    let mut cell = PORTS[slot].lock();
    let port = cell.as_mut().filter(|p| p.launch.pid == owner)?;
    // SAFETY: bounds checked above, only integer fields, unaligned read.
    let req = unsafe { ptr::read_unaligned(address as *const SyscallReq) };
    let active = ACTIVE.fetch_add(1, Ordering::AcqRel) + 1;
    let io = matches!(op, nr::FS_FD_READ | nr::FS_FD_WRITE);
    let parallel = io && FILES_ACTIVE.fetch_add(1, Ordering::AcqRel) != 0;
    // SAFETY: no BSP state or other task can access this address space or port.
    let result = unsafe { port.request(op, req) };
    if io {
        FILES_ACTIVE.fetch_sub(1, Ordering::AcqRel);
        if parallel && (result.is_some() || port.write.is_some())
            && !FILES_REPORTED.swap(true, Ordering::Relaxed) {
            orbita_platform::log_line_fmt(format_args!(
                "desktop: parallel file operations pid={owner} ap={} op={op}", slot + 1
            ));
        }
    }
    ACTIVE.fetch_sub(1, Ordering::AcqRel);
    if active >= 2 && !REPORTED.swap(true, Ordering::Relaxed) {
        orbita_platform::log_line_fmt(format_args!(
            "desktop: parallel syscalls active={active} pid={owner} ap={} op={op}", slot + 1
        ));
    }
    port.count += 1;
    if matches!(op, nr::VIEW_SHOW | nr::VIEW_PATCH | nr::VIEW_TEXT | nr::VIEW_FRAME | nr::VIEW_ICON) {
        Some(result.unwrap_or(u64::MAX))
    } else {
        result
    }
}
