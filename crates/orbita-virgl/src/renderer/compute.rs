//! Ordered per-tile scene lists for the Vulkan compositor. The same baked
//! paths, images and glyph data feed the VirGL and Vulkan paths.
use super::Vec;
use super::damage::{Area, History};
use super::{ATLAS_SIZE, Instance, MAX_INSTANCES, SPRITE_ATLAS, pack_attributes};

mod canvas;
pub use canvas::Canvas;

pub(super) const TILE: u32 = 8;
const FIELDS: usize = 48;
const PHASES: usize = 64;
const GLYPHS: usize = 16 << 20;
const SPRITES: usize = GLYPHS + (ATLAS_SIZE * ATLAS_SIZE) as usize;
/// Storage descriptor capacities in bytes. The shader reads texture offsets
/// from the uniform and uses the rest of the output plane for the backdrop.
pub const SIZES: [u32; 3] = [8 << 20, 36 << 20, 16 << 20];

/// The compute compositor either owns presentation of this scene or
/// returns it to the built-in GL renderer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Draw using the VirGL pipeline.
    Fallback,
    /// Nothing changed since the previous presentation.
    Unchanged,
    /// The updated scene is in the scanout target.
    Rendered,
}

/// Independent textures referenced by the packed display list.
pub struct Images<'a> {
    pub(super) wallpaper: &'a [u32],
    pub(super) changed: bool,
    pub(super) glyphs: &'a [u8],
    pub(super) glyph_dirty: Option<[u32; 4]>,
    pub(super) sprites: &'a [u32],
    pub(super) sprite_dirty: Option<[u32; 4]>,
}

/// Borrowed, ordered batches produced by the shared sprite cache.
pub struct Scene<'a> {
    /// Physical dimensions of the output.
    pub size: [u32; 2],
    pub(super) clear: [f32; 4],
    pub(super) instances: &'a [Instance],
    pub(super) batches: &'a [(usize, usize, bool)],
    pub(super) blur: bool,
    /// Incremental atlas and wallpaper uploads.
    pub images: Images<'a>,
}

fn bytes(words: &[u32]) -> &[u8] {
    // SAFETY: the source contains initialized plain u32 values without padding.
    unsafe { core::slice::from_raw_parts(words.as_ptr().cast(), core::mem::size_of_val(words)) }
}

fn dirty_rows<'a>(
    data: &'a [u8],
    base: usize,
    stride: usize,
    bpp: usize,
    dirty: Option<[u32; 4]>,
    emit: &mut impl FnMut(usize, &'a [u8]),
) {
    let Some([x, y, right, bottom]) = dirty else {
        return;
    };
    if x >= right
        || y >= bottom
        || right as usize > stride
        || bottom as usize > data.len() / (stride * bpp)
    {
        return;
    }
    let len = (right - x) as usize * bpp;
    let offset = (y as usize * stride + x as usize) * bpp;
    let rows = (bottom - y) as usize;
    if rows > 1 && len * 4 >= stride * bpp * 3 {
        let end = offset + (rows - 1) * stride * bpp + len;
        emit(base + offset, &data[offset..end]);
    } else {
        for row in 0..rows {
            let at = offset + row * stride * bpp;
            emit(base + at, &data[at..at + len]);
        }
    }
}

impl<'a> Images<'a> {
    /// Like [Self::uploads], with the glyph subrect expanded to whole
    /// 32-bit words for Vulkan buffer writes. The pitch is word-aligned.
    pub fn aligned_uploads(&self, emit: impl FnMut(usize, &'a [u8])) {
        let aligned=Self {
            glyph_dirty:self.glyph_dirty.map(|[x,y,r,b]|[x & !3, y, r.next_multiple_of(4), b]),
            ..*self
        };
        aligned.uploads(false, emit);
    }

    /// Visit changed portions of the texture binding. Initial allocations
    /// are cleared before partial updates, including transparent padding.
    pub fn uploads(&self, full: bool, mut emit: impl FnMut(usize, &'a [u8])) {
        if full || self.changed {
            emit(0, bytes(self.wallpaper));
        }
        let whole = |size| Some([0, 0, size, size]);
        dirty_rows(
            self.glyphs,
            GLYPHS,
            ATLAS_SIZE as usize,
            1,
            if full {
                whole(ATLAS_SIZE)
            } else {
                self.glyph_dirty
            },
            &mut emit,
        );
        dirty_rows(
            bytes(self.sprites),
            SPRITES,
            SPRITE_ATLAS as usize,
            4,
            if full {
                whole(SPRITE_ATLAS)
            } else {
                self.sprite_dirty
            },
            &mut emit,
        );
    }
}

#[derive(Default)]
/// Reusable staging for a single display. No per-tile allocations.
pub struct Tiles {
    words: Vec<u32>,
    counts: Vec<u32>,
    phases: usize,
    params: [u32; 8],
    history: History,
    sample: Area,
    update: [u32; 4],
}

pub(super) fn grid_bounds(item: &Instance, size: [u32; 2]) -> [usize; 4] {
    let [x, y, w, h] = item.rect;
    let [l, t, r, b] = item.clip;
    let first = |v: f32, n: u32| (v.max(0.0).min(n as f32) as u32 / TILE) as usize;
    let last =
        |v: f32, n: u32| (libm::ceilf(v.max(0.0).min(n as f32)) as u32).div_ceil(TILE) as usize;
    [
        first((x - 0.5).max(l), size[0]),
        first((y - 0.5).max(t), size[1]),
        last((x + w + 0.5).min(r), size[0]),
        last((y + h + 0.5).min(b), size[1]),
    ]
}

pub(super) fn packed(c: [f32; 4]) -> u32 {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    0xff000000 | q(c[0]) << 16 | q(c[1]) << 8 | q(c[2])
}

impl Tiles {
    /// Discard the prior scene after a resize or renderer change.
    pub fn invalidate(&mut self) {
        self.history.reset();
    }

    /// Rectangle of completed pixels to copy, as x, y, width and height.
    pub fn update(&self) -> [u32; 4] {
        self.update
    }

    /// Return false on an unsupported size or excessively dense scene,
    /// allowing the caller to submit the same primitives through VirGL.
    pub fn prepare(&mut self, scene: &Scene<'_>) -> bool {
        let [w, h] = scene.size;
        if w == 0 || h == 0 || w > 8192 || h > 8192 || scene.instances.len() > MAX_INSTANCES {
            return false;
        }
        let (cols, rows) = (w.div_ceil(TILE), h.div_ceil(TILE));
        if w * h + cols * rows > SIZES[2] / 4
            || scene.images.wallpaper.len() != (w * h) as usize
            || scene.images.sprites.len() != (SPRITE_ATLAS * SPRITE_ATLAS) as usize
            || scene.images.glyphs.len() != (ATLAS_SIZE * ATLAS_SIZE) as usize
        {
            return false;
        }
        let (damage, sample) = self.history.advance(scene);
        self.sample = sample;
        self.update = damage.pixels(scene.size);
        self.phases = 0;
        if damage.empty() {
            return true;
        }
        let [sx, sy, _, _] = sample.0;
        self.params = [
            w,
            h,
            (GLYPHS / 4) as u32,
            (SPRITES / 4) as u32,
            packed(scene.clear),
            cols,
            w * h,
            sx as u32 | ((sy as u32) << 16),
        ];
        self.words.clear();
        self.words
            .resize(PHASES + scene.instances.len() * FIELDS, 0);
        for (item, out) in scene
            .instances
            .iter()
            .zip(self.words[PHASES..].chunks_exact_mut(FIELDS))
        {
            pack_attributes(item, out);
        }
        let [cw, ch] = sample.extent();
        self.counts.resize((cw * ch) as usize, 0);
        let mut first = 0;
        let mut cursor = 0;
        for &(start, end, capture) in scene.batches {
            if start != cursor || end < start || end > scene.instances.len() {
                return false;
            }
            if capture && scene.blur {
                if !self.phase(scene, first, start) {
                    return false;
                }
                first = start;
            }
            cursor = end;
        }
        cursor == scene.instances.len() && self.phase(scene, first, cursor)
    }

    fn phase(&mut self, scene: &Scene<'_>, first: usize, end: usize) -> bool {
        let max = SIZES[0] as usize / 4;
        let base = self.words.len();
        if self.phases >= PHASES || base + self.counts.len() > max {
            return false;
        }
        self.words[self.phases] = base as u32;
        self.phases += 1;
        self.counts.fill(0);
        let cols = self.sample.extent()[0] as usize;
        let mut needed = base + self.counts.len();
        for item in &scene.instances[first..end] {
            let [x, y, x1, y1] = self.sample.local(grid_bounds(item, scene.size));
            if x >= x1 || y >= y1 {
                continue;
            }
            needed += (x1 - x) * (y1 - y);
            if needed > max {
                return false;
            }
            for row in y..y1 {
                for count in &mut self.counts[row * cols + x..row * cols + x1] {
                    *count += 1;
                }
            }
        }
        needed += self.counts.iter().filter(|n| **n != 0).count();
        if needed > max {
            return false;
        }
        self.words.resize(needed, 0);
        let mut offset = base + self.counts.len();
        for (i, count) in self.counts.iter_mut().enumerate() {
            if *count == 0 {
                continue;
            }
            self.words[base + i] = offset as u32;
            self.words[offset] = *count;
            offset += 1;
            *count = offset as u32;
            offset += self.words[offset - 1] as usize;
        }
        for index in first..end {
            let [x, y, x1, y1] = self
                .sample
                .local(grid_bounds(&scene.instances[index], scene.size));
            if x >= x1 || y >= y1 {
                continue;
            }
            for row in y..y1 {
                for pos in &mut self.counts[row * cols + x..row * cols + x1] {
                    self.words[*pos as usize] = (PHASES + index * FIELDS) as u32;
                    *pos += 1;
                }
            }
        }
        true
    }

    /// Packed primitives, tile tables and ordered indices for binding zero.
    pub fn words(&self) -> &[u32] {
        &self.words
    }

    /// Frame parameters for binding three.
    pub fn uniform(&self) -> [u32; 8] {
        self.params
    }

    /// Emit draws and backdrop captures in display-list order. The selector
    /// is independent of per-frame word offsets, so recordings can be reused.
    pub fn dispatches(&self, mut emit: impl FnMut([u32; 2], u32)) {
        let draw = self.sample.extent();
        for phase in 0..self.phases {
            if phase != 0 {
                emit(draw.map(|d| d.div_ceil(TILE)), u32::MAX);
            }
            emit(draw, phase as u32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::vec;
    use super::*;

    fn item(rect: [f32; 4], kind: u32) -> Instance {
        let mut item = Instance {
            rect,
            clip: [0., 0., 128., 97.],
            ..Default::default()
        };
        item.params[0] = kind as f32;
        item
    }

    fn list<'a>(instances: &'a [Instance], batches: &'a [(usize, usize, bool)]) -> Scene<'a> {
        Scene {
            size: [128, 97],
            instances,
            batches,
            clear: [0.; 4],
            blur: true,
            images: Images {
                wallpaper: &[],
                changed: false,
                glyphs: &[],
                sprites: &[],
                glyph_dirty: None,
                sprite_dirty: None,
            },
        }
    }

    #[test]
    fn caret_insertion_moves_indices_but_keeps_remote_glass_cached() {
        let mut history = History::default();
        let glass = item([0., 0., 128., 12.], 4);
        let icon = item([5., 4., 15., 18.], 3);
        let caret = item([64., 73., 1., 13.], 0);
        let original = [glass, icon];
        history.advance(&list(&original, &[(0, 2, true)]));
        let changed = history.advance(&list(&[glass, icon, caret], &[(0, 3, true)]));
        assert_eq!(changed.0.pixels([128, 97]), [56, 72, 16, 16]);
        let restored = history.advance(&list(&original, &[(0, 2, true)]));
        assert_eq!(restored, changed);
        let different = history.advance(&list(&original, &[(0, 1, true), (1, 2, true)]));
        assert!(!different.0.empty());
    }

    #[test]
    fn changes_are_confined_and_glass_expands_the_read_region() {
        let mut history = History::default();
        let cursor = item([66., 44., 2., 2.], 3);
        let glass = item([32., 16., 90., 80.], 4);
        let mut objects = [cursor, glass];
        let batches = [(0, 1, false), (1, 2, true)];
        assert_eq!(
            history
                .advance(&list(&objects, &batches))
                .0
                .pixels([128, 97]),
            [0, 0, 128, 97]
        );
        assert!(history.advance(&list(&objects, &batches)).0.empty());
        objects[0].rect[0] += 8.;
        let (changed, read) = history.advance(&list(&objects, &batches));
        assert_eq!(changed.0, [6, 3, 12, 8]);
        assert_eq!(read.0, [4, 1, 14, 10]);
        objects[0].uv = [0., 0., 0.125, 0.125];
        history.advance(&list(&objects, &batches));
        let mut scene = list(&objects, &batches);
        scene.images.sprite_dirty = Some([12, 45, 27, 60]);
        assert!(!history.advance(&scene).0.empty());
    }

    #[test]
    fn a_refracting_rim_tracks_distant_damage_and_expands_input_footprint() {
        let mut history = History::default();
        let batches = [(0, 1, false), (1, 2, true)];
        let mut lens = item([16., 0., 100., 96.], 4);
        lens.params[2] = 0.91;
        lens.extra[2] = 36.;
        let mut objects = [item([61., 44., 2., 2.], 3), lens];
        history.advance(&list(&objects, &batches));
        objects[0].rect[0] += 3.;
        let (changed, read) = history.advance(&list(&objects, &batches));
        // Include the half pixel antialias fringe on integer tile edges.
        assert_eq!(changed.0, grid_bounds(&lens, [128, 97]));
        assert_eq!(read.pixels([128, 97]), [0, 0, 128, 97]);
        assert!(history.advance(&list(&objects, &batches)).0.empty());
    }

    #[test]
    fn scene_order_clipping_capture_and_last_partial_tile() {
        let bg = item([0., 0., 128., 97.], 6);
        let icon = item([41., 41., 5., 6.], 3);
        let mut clipped = icon;
        clipped.clip = [87., 23., 120., 98.];
        let mut objects = [bg, icon, clipped, item([5., 1., 10., 80.], 4)];
        let wall = vec![0; 128 * 97];
        let glyph = vec![0; (ATLAS_SIZE * ATLAS_SIZE) as usize];
        let sprites = vec![0; (SPRITE_ATLAS * SPRITE_ATLAS) as usize];
        let batches = [(0, 3, false), (3, 4, true)];
        let prepare = |store: &mut Tiles, items: &[Instance]| {
            let mut scene = list(items, &batches);
            scene.images.glyphs = &glyph;
            scene.images.sprites = &sprites;
            scene.images.wallpaper = &wall;
            store.prepare(&scene)
        };
        let mut tiles = Tiles::default();
        assert!(prepare(&mut tiles, &objects));
        let q = tiles.words();
        let tile = q[q[0] as usize + 16 * 5 + 5] as usize;
        assert_eq!(&q[tile..tile + 3], &[2, 64, 112]);
        assert_eq!(q[q[1] as usize + 16 * 5 + 5], 0);
        let last = q[q[0] as usize + 16 * 13 - 1] as usize;
        assert_eq!(&q[last..last + 2], &[1, 64]);
        let mut passes = Vec::new();
        tiles.dispatches(|g, i| passes.push((g, i)));
        assert_eq!(passes, [([16, 13], 0), ([2, 2], u32::MAX), ([16, 13], 1)]);
        objects[1].rect[0] += 8.;
        assert!(prepare(&mut tiles, &objects));
        assert_eq!(tiles.update(), [40, 40, 16, 8]);
        assert_eq!(tiles.uniform()[7], 5 | 5 << 16);
        let words = tiles.words();
        let tile = words[words[0] as usize + 1] as usize;
        assert_eq!(&words[tile..tile + 3], &[2, 64, 112]);
        assert!(prepare(&mut tiles, &objects));
        assert_eq!(tiles.update(), [0; 4]);
        tiles.invalidate();
        assert!(prepare(&mut tiles, &objects));
        assert_eq!(tiles.update(), [0, 0, 128, 97]);
    }

    #[test]
    fn dirty_rows_preserve_stride_and_do_not_upload_unrelated_columns() {
        let data = [5u8; 128];
        let mut regions = Vec::new();
        dirty_rows(&data, 256, 8, 4, Some([1, 1, 4, 3]), &mut |at, src| {
            regions.push((at, src.len()))
        });
        assert_eq!(regions, [(292, 12), (324, 12)]);
        regions.clear();
        dirty_rows(&data, 256, 8, 4, Some([0, 1, 8, 4]), &mut |at, src| {
            regions.push((at, src.len()))
        });
        assert_eq!(regions, [(288, 96)]);
    }
}
