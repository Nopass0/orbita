//! One pool holds an open-file lease received over this client's Unix stream.
//! Buffer IDs own the lease independently of the lifetime of the pool ID.
#[cfg(not(feature = "tools"))]
use crate::prelude::*;
#[cfg(any(test, feature = "tools"))]
use super::Frame;
use super::Result;
use crate::runtime::{Descriptor, Memory, Store, events::Passed, locks::Registry};
use alloc::rc::Rc;

#[cfg(not(feature = "tools"))]
mod damage;
mod layers;
#[cfg(all(feature = "frame-turn", not(feature = "tools")))]
mod turn;
#[cfg(not(feature = "tools"))]
pub(super) use damage::Damage;

const MAX_POOL: u32 = 32 << 20;
const MAX_FRAME: usize = 8 << 20;

pub(super) struct Pixels<'a> {
    pub fs: &'a Store,
    pub locks: &'a mut Registry,
    pub memory: &'a Memory,
    pub family: &'a crate::runtime::process::Family,
}

struct File {
    descriptor: Descriptor,
    inode: u64,
}

impl File {
    fn contains(&self, size: usize, cx: &mut Pixels<'_>) -> bool {
        let name = self.descriptor.current_path();
        cx.fs.file_len(name.as_ref()).is_some_and(|n| n >= size)
            && cx.locks.path_for_inode(self.inode) == Some(name.as_ref())
    }
}

pub(super) struct Pool {
    pub(super) hd: bool,
    file: Rc<File>,
    size: u32,
}

impl Pool {
    pub fn open(fd: Passed, size: u32, cx: &mut Pixels<'_>) -> Result<Self> {
        let descriptor = fd
            .into_display_file()
            .map_err(|_| "unreadable shared file")?;
        let name = descriptor.current_path();
        if !cx.fs.has_file(name.as_ref()) {
            return Err("missing shared file");
        }
        let inode = cx.locks.inode(&name);
        let file = Rc::new(File { descriptor, inode });
        let mut pool = Self {
            file,
            size: 0,
            hd: false,
        };
        pool.grow(size, cx)?;
        Ok(pool)
    }

    pub fn grow(&mut self, size: u32, cx: &mut Pixels<'_>) -> Result<()> {
        if size <= self.size || size > MAX_POOL || !self.file.contains(size as usize, cx) {
            return Err("invalid shared pool extent");
        }
        self.size = size;
        Ok(())
    }

    pub fn buffer(&self, [offset, w, h, stride, format]: [u32; 5]) -> Result<Buffer> {
        let (width, height) = if self.hd { (1920, 1080) } else { (1280, 720) };
        if !(1..=width).contains(&w)
            || !(1..=height).contains(&h)
            || stride < w * 4
            || stride % 4 != 0
            || offset % 4 != 0
            || format > 1
        {
            return Err("unsupported shared buffer geometry or format");
        }
        let len = (h - 1)
            .checked_mul(stride)
            .and_then(|n| n.checked_add(w * 4))
            .ok_or("shared buffer span overflow")?;
        let cap = if self.hd { MAX_FRAME } else { 4 << 20 };
        if len as usize > cap || offset.checked_add(len).is_none_or(|end| end > self.size) {
            return Err("shared buffer crosses pool");
        }
        Ok(Buffer {
            file: self.file.clone(),
            offset,
            w,
            h,
            stride,
            len,
            format,
        })
    }
}

pub(super) struct Buffer {
    file: Rc<File>,
    offset: u32,
    w: u32,
    h: u32,
    stride: u32,
    len: u32,
    format: u32,
}

/// Freeze each commit while the client is suspended. Only the last
/// complete snapshot in a GUI slice needs conversion for presentation.
#[derive(Default)]
pub(super) struct Queue {
    #[cfg(all(any(feature = "syscall-tail", feature = "input-profile"), not(feature = "tools")))]
    pub(super) input: super::gesture::Trace,
    #[cfg(all(feature = "source-key-proof", not(feature = "tools")))]
    pub(super) keys: super::keyboard::proof::Trace,
    #[cfg(all(feature = "frame-turn", not(feature = "tools")))]
    pub(super) turn: turn::Turn,
    pending: Option<Snapshot>,
    repaint: Option<Rc<(u32, u32)>>,
    #[cfg(feature = "tools")]
    backdrop: Option<Snapshot>,
    #[cfg(not(feature = "tools"))]
    undo: layers::Undo,
    spare: Vec<u8>,
    #[cfg(not(feature = "tools"))]
    history: damage::History,
    pub(super) metrics: Option<Box<crate::runtime::metrics::Frames>>,
}

impl Queue {
    #[cfg(any(test, feature = "tools"))]
    pub(super) fn commit(&mut self, source: &Buffer, cx: &mut Pixels<'_>) -> Result<&mut Snapshot> {
        #[cfg(not(feature = "tools"))]
        self.invalidate_damage();
        self.capture(source, cx, 0..source.len as usize)?;
        self.pending.as_mut().ok_or("missing Wayland snapshot")
    }

    fn capture(
        &mut self,
        source: &Buffer,
        cx: &mut Pixels<'_>,
        span: core::ops::Range<usize>,
    ) -> Result<()> {
        let reused = self.spare.capacity() >= source.len as usize;
        let next = source.snapshot(cx, core::mem::take(&mut self.spare), span)?;
        if let Some(stats) = &mut self.metrics {
            stats.commits += 1;
            stats.peer_commits += u64::from(next.peer);
            stats.bytes += u64::from(source.len);
            stats.reused += u64::from(reused);
            stats.replaced += u64::from(self.pending.is_some());
        }
        if let Some(old) = self.pending.replace(next) {
            self.spare = old.raw;
        }
        Ok(())
    }
    #[cfg(not(feature = "tools"))]
    pub(super) fn take_window(&mut self, shown: &mut Option<Rc<(u32, u32)>>) -> Option<WindowFrame> {
        self.replay();
        let frame = self.pending.take()?;
        #[cfg(feature = "frame-turn")]
        self.turn.taken();
        *shown = frame.owner.clone();
        Some(WindowFrame(frame, self.history.issued.clone(), core::mem::take(&mut self.undo)))
    }
    #[cfg(test)]
    pub(super) fn take(&mut self) -> Option<Frame> {
        self.pending.take().map(Snapshot::finish)
    }
    #[cfg(any(test, feature = "tools"))]
    pub(super) fn recycle(&mut self, storage: Vec<u8>) {
        #[cfg(not(feature = "tools"))]
        self.invalidate_damage();
        if storage.capacity() <= MAX_FRAME && storage.capacity() >= self.spare.capacity() {
            self.spare = storage;
        }
    }
    #[cfg(test)]
    pub(super) fn is_none(&self) -> bool {
        self.pending.is_none()
    }
}

pub(super) struct Snapshot {
    raw: Vec<u8>,
    peer: bool,
    start: usize,
    pub(super) owner: Option<Rc<(u32, u32)>>,
    pub(super) width: u32,
    pub(super) height: u32,
    stride: u32,
    format: u32,
}

/// A frozen wl_shm commit in the application's original four-byte layout.
/// No references to the guest mapping survive a buffer release.
#[cfg(not(feature = "tools"))]
pub struct WindowFrame(Snapshot, Option<Rc<damage::Layout>>, layers::Undo);

#[cfg(not(feature = "tools"))]
impl WindowFrame {
    /// Width and height after applying xdg window geometry.
    pub fn dimensions(&self) -> (u32, u32) {
        (self.0.width, self.0.height)
    }

    /// Byte distance between adjacent visible rows, including any padding.
    pub fn stride(&self) -> usize {
        self.0.stride as usize
    }

    /// True for premultiplied ARGB8888. XRGB8888 ignores the high byte.
    pub fn has_alpha(&self) -> bool {
        self.0.format == 0
    }

    /// A cropped row view. Only the first width * 4 bytes in each row are pixels.
    pub fn rows(&self) -> &[u8] {
        let end = self.0.start + (self.0.height as usize - 1) * self.stride()
            + self.0.width as usize * 4;
        &self.0.raw[self.0.start..end]
    }
}

impl Buffer {
    pub(super) fn dimensions(&self) -> (u32, u32) {
        (self.w, self.h)
    }

    #[cfg(test)]
    pub fn sample(&self, cx: &mut Pixels<'_>) -> Result<Frame> {
        Ok(self.snapshot(cx, Vec::new(), 0..self.len as usize)?.finish())
    }

    fn snapshot(
        &self,
        cx: &mut Pixels<'_>,
        mut raw: Vec<u8>,
        span: core::ops::Range<usize>,
    ) -> Result<Snapshot> {
        if !self.file.contains((self.offset + self.len) as usize, cx) {
            return Err("shared buffer no longer backed");
        }
        let need = self.len as usize;
        let read = if span == (0..need) {
            raw.try_reserve_exact(need.saturating_sub(raw.len()))
                .map_err(|_| "shared buffer allocation")?;
            raw.resize(need, 0);
            cx.memory.read_shared_range(self.file.inode, self.offset as u64, &mut raw)
        } else {
            if raw.len() != need || span.is_empty() || span.end > need {
                return Err("invalid damage span");
            }
            cx.memory.read_shared_slice(
                self.file.inode, self.offset as u64, need, span.start, &mut raw[span.clone()],
            )
        };
        let mut peer = false;
        if read.is_err() {
            // A client can send a readable file after munmap, or fill it
            // with pwrite without mapping it. The pool still owns the
            // original open description. Do not look up a new path, and
            // do not fall back to stale bytes if any process still maps it.
            if cx.memory.has_shared_file(self.file.inode) {
                return Err("buffer has no readable shared mapping");
            }
            // The submitting process may have received the whole pool
            // from its renderer. Select exactly one readable alias in the
            // same stopped family. Never combine fragments across peers.
            let mut mapped = false;
            peer = cx.family.parked_memory().any(|vm| {
                if !vm.has_shared_file(self.file.inode) {
                    return false;
                }
                mapped = true;
                vm.read_shared_slice(
                    self.file.inode, self.offset as u64, need, span.start, &mut raw[span.clone()],
                ).is_ok()
            });
            if !peer {
                if mapped {
                    return Err("buffer has no complete readable shared mapping");
                }
                let name = self.file.descriptor.current_path();
                let offset = self.offset as usize;
                if let Some(file) = cx.fs.block(name.as_ref()) {
                    let out = &mut raw[span.clone()];
                    let read = file.read(offset + span.start, out.len(), |delta, part| {
                        out[delta..delta + part.len()].copy_from_slice(part);
                        Ok(())
                    });
                    if read != Ok(out.len()) {
                        return Err("missing committed shared file");
                    }
                } else {
                    let bytes = cx.fs.files.get(name.as_ref())
                        .and_then(|file| file.get(offset..offset + need))
                        .ok_or("missing committed shared file")?;
                    raw[span.clone()].copy_from_slice(&bytes[span]);
                }
            }
        }
        Ok(Snapshot {
            raw,
            peer,
            start: 0,
            owner: None,
            width: self.w,
            height: self.h,
            stride: self.stride,
            format: self.format,
        })
    }
}

impl Snapshot {
    pub(super) fn viewport(&mut self, [x, y, width, height]: [u32; 4]) -> Result<()> {
        if width == 0
            || height == 0
            || x.checked_add(width).is_none_or(|end| end > self.width)
            || y.checked_add(height).is_none_or(|end| end > self.height)
        {
            return Err("invalid xdg window bounds");
        }
        // The underlying shared range, including stride, was validated on
        // buffer creation and copied only once before releasing wl_buffer.
        self.start = y as usize * self.stride as usize + x as usize * 4;
        self.width = width;
        self.height = height;
        Ok(())
    }

    #[cfg(any(test, feature = "tools"))]
    fn finish(self) -> Frame {
        let mut raw = self.raw;
        // wl_shm ARGB8888 is premultiplied, XRGB8888 has no alpha.
        // Blend transparent decorations over the opaque display backing.
        // The destination advances by three bytes per pixel, so it never
        // overtakes the next unread group of four. Reuse this checked copy
        // instead of allocating a second picture during every commit.
        let mut dst = 0;
        for y in 0..self.height as usize {
            let start = self.start + y * self.stride as usize;
            for src in (start..start + self.width as usize * 4).step_by(4) {
                let [b, g, r, a]: [u8; 4] = raw[src..src + 4].try_into().unwrap();
                let pixel = if self.format == 1 || a == 255 {
                    [r, g, b]
                } else {
                    let dim = 255 - a as u16;
                    let blend = |value: u8, base: u16| {
                        value.saturating_add(((base * dim + 127) / 255) as u8)
                    };
                    [blend(r, 24), blend(g, 26), blend(b, 30)]
                };
                raw[dst..dst + 3].copy_from_slice(&pixel);
                dst += 3;
            }
        }
        raw.truncate(dst);
        Frame {
            rgb: raw,
            owner: self.owner,
            width: self.width,
            height: self.height,
        }
    }
}

#[test]
fn cropping_uses_explicit_origin_and_original_stride_before_in_place_conversion() {
    let mut data = Snapshot {
        peer: false,
        raw: vec![0; 3 * 24],
        owner: None,
        width: 5,
        height: 3,
        start: 0,
        stride: 24,
        format: 1,
    };
    for (at, color) in [(28, 1), (32, 2), (52, 3), (56, 4)] {
        data.raw[at..at + 4].copy_from_slice(&[color, 10, 20, 255]);
    }
    assert!(data.viewport([u32::MAX, 1, 2, 2]).is_err());
    assert!(data.viewport([1, 1, 2, 3]).is_err());
    data.viewport([1, 1, 2, 2]).unwrap();
    let result = data.finish();
    assert_eq!((result.width, result.height), (2, 2));
    assert_eq!(result.rgb, [20, 10, 1, 20, 10, 2, 20, 10, 3, 20, 10, 4]);
}

#[cfg(all(test, not(feature = "tools")))]
#[test]
fn native_window_shares_only_the_visible_span_and_returns_storage() {
    let id = Rc::new((8, 11));
    let mut snapshot = Snapshot {
        peer: false,
        raw: (0..72).collect(),
        owner: Some(id.clone()),
        width: 5,
        height: 3,
        start: 0,
        stride: 24,
        format: 0,
    };
    let address = snapshot.raw.as_ptr();
    snapshot.viewport([1, 1, 2, 2]).unwrap();
    let mut queue = Queue { pending: Some(snapshot), ..Queue::default() };
    let mut shown = None;
    let frame = queue.take_window(&mut shown).unwrap();
    assert!(Rc::ptr_eq(&id, shown.as_ref().unwrap()));
    assert_eq!(frame.dimensions(), (2, 2));
    assert_eq!(frame.stride(), 24);
    assert!(frame.has_alpha());
    assert_eq!(frame.rows(), (28..60).collect::<Vec<_>>());
    assert!(queue.take_window(&mut shown).is_none());
    assert!(Rc::ptr_eq(&id, shown.as_ref().unwrap()));
    queue.recycle(frame.0.raw);
    assert_eq!(queue.spare.as_ptr(), address);
}
