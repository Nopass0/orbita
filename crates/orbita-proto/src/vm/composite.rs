//! Direct-boot display list. The guest publishes descriptors in reserved
//! low memory and issues a synchronous doorbell. Data is borrowed only
//! while the single vCPU is stopped. No shader or host address is supplied.
use super::{FRAME, HEAP, MAX_DISPLAY_PIXELS, RAM_END, STACK_TOP};
use core::ops::Range;

/// Read to negotiate support. Old hosts return an unrelated value.
pub const VERSION_PORT: u16 = 0x554;
/// Write VERSION to submit a frame. Read 1 for a completed submission.
pub const SUBMIT_PORT: u16 = 0x558;
pub const VERSION: u32 = u32::from_le_bytes(*b"OVK1");
/// The guest stack grows down. The list begins just above it.
pub const LIST: usize = STACK_TOP as usize;
pub const HEADER: usize = 16;
pub const ENTRY: usize = 3;
pub const MAX_WRITES: usize = 1 + 2048 * 2;
pub const LIST_BYTES: usize = (HEADER + MAX_WRITES * ENTRY) * 4;
pub const SCENE_BYTES: usize = 8 << 20;
pub const GLYPHS: usize = 16 << 20;
pub const SPRITES: usize = GLYPHS + (2048 * 2048);
pub const IMAGE_BYTES: usize = SPRITES + (2048 * 2048 * 4);
pub const LAYERS: usize = 64;
pub const FIELDS: usize = 48;
pub const MAX_ITEMS: usize = 8192;
pub const TILE: u32 = 8;
const _: () = assert!(LIST + LIST_BYTES <= FRAME as usize);

/// Explicit little-endian words. Offsets in the descriptor table are in
/// bytes except for tile positions and the pixel rectangle to present.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub size: [u32; 2],
    pub clear: u32,
    pub tile_origin: u32,
    pub groups: [u32; 2],
    pub update: [u32; 4],
    pub layers: u32,
    pub address: u32,
    pub bytes: u32,
    pub writes: u32,
}

fn words<const N: usize>(src: &[u8]) -> Option<[u32; N]> {
    let mut fields = [0; N];
    for (out, bytes) in fields.iter_mut().zip(src.get(..N * 4)?.chunks_exact(4)) {
        *out = u32::from_le_bytes(bytes.try_into().ok()?);
    }
    Some(fields)
}

fn span(at: u32, n: u32) -> Option<Range<usize>> {
    let end = at.checked_add(n)?;
    if n == 0 || (n | at) & 3 != 0 || u64::from(at) < HEAP || u64::from(end) > RAM_END {
        return None;
    }
    Some(at as usize..end as usize)
}

impl Header {
    pub fn encode(self) -> [u32; HEADER] {
        let [w, h] = self.size;
        let [cols, rows] = self.groups;
        let [x, y, dx, dy] = self.update;
        [
            VERSION,
            w,
            h,
            self.clear,
            self.tile_origin,
            cols,
            rows,
            x,
            y,
            dx,
            dy,
            self.layers,
            self.address,
            self.bytes,
            self.writes,
            0,
        ]
    }

    pub fn decode(data: &[u8], size: [u32; 2]) -> Option<Self> {
        let [
            VERSION,
            w,
            h,
            clear,
            tile_origin,
            cols,
            rows,
            x,
            y,
            dx,
            dy,
            layers,
            address,
            bytes,
            writes,
            0,
        ] = words::<HEADER>(data)?
        else {
            return None;
        };
        let (ox, oy) = (tile_origin & 0xffff, tile_origin >> 16);
        if size != [w, h]
            || w == 0
            || h == 0
            || w > 2048
            || h > 2048
            || (w * h) as usize > MAX_DISPLAY_PIXELS
            || cols == 0
            || rows == 0
            || ox.checked_add(cols)? > w.div_ceil(TILE)
            || oy.checked_add(rows)? > h.div_ceil(TILE)
            || dx == 0
            || dy == 0
            || x < ox * TILE
            || y < oy * TILE
            || x.checked_add(dx)? > w.min((ox + cols) * TILE)
            || y.checked_add(dy)? > h.min((oy + rows) * TILE)
            || !(1..=LAYERS as u32).contains(&layers)
            || !(LAYERS * 4..=SCENE_BYTES).contains(&(bytes as usize))
            || writes as usize > MAX_WRITES
        {
            return None;
        }
        span(address, bytes)?;
        Some(Self {
            size,
            clear,
            tile_origin,
            groups: [cols, rows],
            update: [x, y, dx, dy],
            layers,
            address,
            bytes,
            writes,
        })
    }

    pub fn list_size(self) -> usize {
        (HEADER + self.writes as usize * ENTRY) * 4
    }
    pub fn scene(self) -> Option<Range<usize>> {
        span(self.address, self.bytes)
    }
}

/// One write to the persistent wallpaper or atlas storage binding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upload {
    pub target: usize,
    pub source: Range<usize>,
}

impl Upload {
    /// Ordered non-overlapping writes bound the combined transfer to IMAGE_BYTES.
    pub fn decode(data: &[u8], previous_end: usize) -> Option<Self> {
        let [offset, address, len] = words::<ENTRY>(data)?;
        let target = offset as usize;
        if target < previous_end
            || target & 3 != 0
            || target.checked_add(len as usize)? > IMAGE_BYTES
        {
            return None;
        }
        Some(Self {
            target,
            source: span(address, len)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn valid() -> Header {
        Header {
            size: [1217, 723],
            clear: 0xff112233,
            tile_origin: 1 << 16 | 2,
            groups: [151, 90],
            update: [16, 8, 1201, 715],
            layers: 3,
            address: HEAP as u32,
            bytes: 4096,
            writes: 4,
        }
    }
    fn decode(h: Header) -> Option<Header> {
        let words = h.encode().map(u32::to_le_bytes);
        Header::decode(words.as_flattened(), valid().size)
    }
    #[test]
    fn edge_tiles_and_nonzero_origin_round_trip() {
        assert_eq!(decode(valid()), Some(valid()));
        assert_eq!(valid().list_size(), 112);
        assert!(Header::decode(&[0; 63], valid().size).is_none());
        for h in [
            Header {
                layers: 65,
                ..valid()
            },
            Header {
                groups: [0, 1],
                ..valid()
            },
            Header {
                groups: [152, 90],
                ..valid()
            },
            Header {
                size: [1200, 723],
                ..valid()
            },
            Header {
                groups: [1, u32::MAX],
                ..valid()
            },
            Header {
                update: [16, 8, 1202, 715],
                ..valid()
            },
            Header {
                update: [15, 8, 10, 8],
                ..valid()
            },
            Header {
                update: [16, 8, u32::MAX, 1],
                ..valid()
            },
            Header {
                bytes: 255,
                ..valid()
            },
            Header {
                bytes: SCENE_BYTES as u32 + 4,
                ..valid()
            },
            Header {
                writes: MAX_WRITES as u32 + 1,
                ..valid()
            },
            Header {
                address: 0,
                ..valid()
            },
            Header {
                address: u32::MAX - 3,
                ..valid()
            },
        ] {
            assert!(decode(h).is_none(), "{h:?}");
        }
    }
    #[test]
    fn transfers_stay_inside_both_guest_heap_and_atlas() {
        let end = RAM_END as u32;
        let last = IMAGE_BYTES as u32 - 4;
        let read =
            |a, b, n, prev| Upload::decode([a, b, n].map(u32::to_le_bytes).as_flattened(), prev);
        assert!(read(last, end - 4, 4, last as usize).is_some());
        assert!(read(last, end - 4, 4, last as usize + 1).is_none());
        assert!(read(last, end - 8, 8, 0).is_none());
        assert!(read(0, end - 4, 8, 0).is_none());
        assert!(read(0, HEAP as u32 - 4, 4, 0).is_none());
        assert!(read(2, end - 4, 4, 0).is_none());
        assert!(read(0, end - 5, 4, 0).is_none());
        assert!(read(0, end - 4, 0, 0).is_none());
    }
}
