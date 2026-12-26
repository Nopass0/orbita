//! One-way, bounded canvas snapshots and pure CSS/PNG conversion. Inputs
//! originate in this realm's own heap. There is no API for reading UI,
//! network or file pixels or for obtaining a reference to another canvas.
use super::{Caller, Host, Realm};
use alloc::{string::String, vec::Vec};

/// Native colour and PNG conversions. Both receive only the supplied bytes.
#[derive(Clone, Copy)]
pub struct CanvasCodec {
    pub color: fn(&str) -> Option<[u8; 4]>,
    pub png: fn(u32, u32, &[u8]) -> Option<String>,
}

/// A complete straight-alpha image for a canvas in the current document.
pub struct CanvasFrame {
    pub key: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

const PIXELS: usize = 65536;
const UPDATES: usize = 8;

#[derive(Default)]
pub(super) struct Canvas {
    codec: Option<CanvasCodec>,
    frames: Vec<CanvasFrame>,
    pixels: usize,
    exports: usize,
    colors: usize,
}

impl Realm {
    /// Enable the optional image conversion bridge on a browser realm.
    pub fn with_canvas(mut self, codec: CanvasCodec) -> Self {
        self.store.data_mut().canvas.codec = Some(codec);
        self
    }

    /// Delivery is coupled to a successfully decoded DOM transaction.
    pub fn take_canvases(&mut self) -> Vec<CanvasFrame> {
        let state = &mut self.store.data_mut().canvas;
        state.pixels = 0;
        state.exports = 0;
        state.colors = 0;
        core::mem::take(&mut state.frames)
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn frame(
    mut c: Caller<Host>,
    key: i32,
    w: i32,
    h: i32,
    src: i32,
    n: i32,
    dst: i32,
    limit: i32,
) -> i32 {
    let Some(codec) = c.data().canvas.codec else {
        return 0;
    };
    let Some(memory) = c.get_export("memory").and_then(|e| e.into_memory()) else {
        return 0;
    };
    let (src, dst) = (src as u32 as usize, dst as u32 as usize);
    let Some(end) = src.checked_add(n as u32 as usize) else {
        return 0;
    };
    if key == -1 {
        if !(1..=128).contains(&n) || limit != 4 || c.data().canvas.colors >= 512 {
            return 0;
        }
        c.data_mut().canvas.colors += 1;
        let Some(rgba) = memory
            .data(&c)
            .get(src..end)
            .and_then(|b| core::str::from_utf8(b).ok())
            .and_then(codec.color)
        else {
            return 0;
        };
        return if memory.write(&mut c, dst, &rgba).is_ok() {
            4
        } else {
            0
        };
    }
    if key < 0 || !(1..=2048).contains(&w) || !(1..=2048).contains(&h) {
        return 0;
    }
    let pixels = (w * h) as usize;
    if pixels > PIXELS || pixels * 4 != n as usize {
        return 0;
    }
    if key == 0 {
        // toDataURL is explicit and capped independently of normal paint.
        let state = &mut c.data_mut().canvas;
        if state.exports + pixels > 2 * PIXELS || limit != 180224 {
            return 0;
        }
        state.exports += pixels.max(4096);
        let Some(raw) = memory.data(&c).get(src..end) else {
            return 0;
        };
        let Some(result) = (codec.png)(w as u32, h as u32, raw) else {
            return 0;
        };
        if result.len() <= limit as usize && memory.write(&mut c, dst, result.as_bytes()).is_ok() {
            return result.len() as i32;
        }
        return 0;
    }
    let state = &c.data().canvas;
    if state.frames.len() >= UPDATES || state.pixels + pixels > 2 * PIXELS {
        return 0;
    }
    let Some(raw) = memory.data(&c).get(src..end) else {
        return 0;
    };
    let mut rgba = Vec::new();
    if rgba.try_reserve_exact(raw.len()).is_err() {
        return 0;
    }
    rgba.extend_from_slice(raw);
    let state = &mut c.data_mut().canvas;
    state.pixels += pixels;
    state.frames.push(CanvasFrame {
        key: key as u32,
        width: w as u32,
        height: h as u32,
        rgba,
    });
    1
}
