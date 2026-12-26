//! One pool holds an open-file lease received over this client's Unix stream.
//! Buffer IDs own the lease independently of the lifetime of the pool ID.
use super::{Frame, Result};
use crate::runtime::{Descriptor, Memory, Store, events::Passed, locks::Registry};
use std::rc::Rc;

const MAX_POOL: u32 = 32 << 20;
const MAX_FRAME: usize = 4 << 20;

pub(super) struct Pixels<'a> {
    pub fs: &'a Store,
    pub locks: &'a mut Registry,
    pub memory: &'a Memory,
}

struct File {
    descriptor: Descriptor,
    inode: u64,
}

impl File {
    fn contains(&self, size: usize, cx: &mut Pixels<'_>) -> bool {
        let name = self.descriptor.current_path();
        cx.fs
            .files
            .get(name.as_ref())
            .is_some_and(|data| data.len() >= size)
            && cx.locks.path_for_inode(self.inode) == Some(name.as_ref())
    }
}

pub(super) struct Pool {
    file: Rc<File>,
    size: u32,
}

impl Pool {
    pub fn open(fd: Passed, size: u32, cx: &mut Pixels<'_>) -> Result<Self> {
        let descriptor = fd
            .into_display_file()
            .map_err(|_| "unreadable shared file")?;
        let name = descriptor.current_path();
        if !cx.fs.files.contains_key(name.as_ref()) {
            return Err("missing shared file");
        }
        let inode = cx.locks.inode(&name);
        let file = Rc::new(File { descriptor, inode });
        let mut pool = Self { file, size: 0 };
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
        if !(1..=1280).contains(&w)
            || !(1..=720).contains(&h)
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
        if len as usize > MAX_FRAME || offset.checked_add(len).is_none_or(|end| end > self.size) {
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

impl Buffer {
    pub fn sample(&self, cx: &mut Pixels<'_>) -> Result<Frame> {
        if !self.file.contains((self.offset + self.len) as usize, cx) {
            return Err("shared buffer no longer backed");
        }
        let mut raw = vec![0; self.len as usize];
        cx.memory
            .read_shared_range(self.file.inode, self.offset as u64, &mut raw)
            .map_err(|_| "buffer has no readable shared mapping")?;
        // wl_shm ARGB8888 is premultiplied, XRGB8888 has no alpha.
        // Blend transparent decorations over the opaque display backing.
        // The destination advances by three bytes per pixel, so it never
        // overtakes the next unread group of four. Reuse this checked copy
        // instead of allocating a second picture during every commit.
        let mut dst = 0;
        for y in 0..self.h as usize {
            let start = y * self.stride as usize;
            for src in (start..start + self.w as usize * 4).step_by(4) {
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
        Ok(Frame {
            rgb: raw,
            owner: None,
            width: self.w,
            height: self.h,
        })
    }
}
