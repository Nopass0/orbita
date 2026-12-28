//! Visible damage when switching the dynamic layers above one opaque photo.
//!
//! A wallpaper and its preblurred tiles are shared between both histories.
//! Outside the union of their dynamic commands both images are identical,
//! even when the ordering, count and colour of every window have changed.
use super::{Rect, SavedScene, SoftRenderer, Vec};
use alloc::sync::Arc;

type TileRow = u128;
const COLUMNS: usize = TileRow::BITS as usize;
const TILE_W: usize = 32;
const TILE_H: usize = 16;
const ROWS: usize = 2160 / TILE_H;
const MAX_RECTS: usize = 256;

impl SavedScene {
    /// The caller has just exchanged a photo theme and painted the new frame.
    /// Cover every dynamic command in *both* complete scenes. Only a shared,
    /// pixel-identical background permits this optimization. A missing or
    /// fragmented region list means that the caller must copy the whole screen.
    /// The separate pointer pass extends the returned areas before presentation.
    pub fn photo_display_regions(&self, current: &SoftRenderer) -> Option<Vec<Rect>> {
        let old = &self.renderer;
        if !self.displayed
            || current.force_full
            || old.force_full
            || current.cache_key == 0
            || current.cache_key != old.cache_key
            || (current.width, current.height) != (old.width, old.height)
            || current.cache.len() != current.width.checked_mul(current.height)? as usize
            || !Arc::ptr_eq(&current.cache, &old.cache)
            || !Arc::ptr_eq(&current.blur, &old.blur)
        {
            return None;
        }
        regions(
            current.width as usize,
            current.height as usize,
            old.prev
                .values()
                .chain(current.prev.values())
                .map(|entry| entry.bounds),
        )
    }
}

fn regions(w: usize, h: usize, rects: impl Iterator<Item = Rect>) -> Option<Vec<Rect>> {
    if w == 0 || h == 0 || w > COLUMNS * TILE_W || h > ROWS * TILE_H {
        return None;
    }
    let mut tiles = [0 as TileRow; ROWS];
    for rect in rects {
        if rect.is_empty() {
            continue;
        }
        let rect = super::snap_out(rect.inset(-1.));
        let x0 = (rect.x as usize).min(w) / TILE_W;
        let x1 = (rect.right() as usize).min(w).div_ceil(TILE_W);
        let y0 = (rect.y as usize).min(h) / TILE_H;
        let y1 = (rect.bottom() as usize).min(h).div_ceil(TILE_H);
        if x0 >= x1 || y0 >= y1 {
            continue;
        }
        let columns = (TileRow::MAX << x0) & (TileRow::MAX >> (COLUMNS - x1));
        for row in &mut tiles[y0..y1] {
            *row |= columns;
        }
    }
    let mut areas = Vec::new();
    let mut y = 0;
    while y < h.div_ceil(TILE_H) {
        let first = y * TILE_H;
        let mut row = tiles[y];
        y += 1;
        while y < h.div_ceil(TILE_H) && tiles[y] == row {
            y += 1;
        }
        let height = (y * TILE_H).min(h) - first;
        while row != 0 {
            let begin = row.trailing_zeros() as usize;
            let end = begin + (row >> begin).trailing_ones() as usize;
            let x = begin * TILE_W;
            let width = (end * TILE_W).min(w) - x;
            if areas.len() >= MAX_RECTS {
                return None;
            }
            areas.try_reserve(1).ok()?;
            areas.push(Rect::new(
                x as f32,
                first as f32,
                width as f32,
                height as f32,
            ));
            if end == COLUMNS {
                break;
            }
            row &= TileRow::MAX << end;
        }
    }
    (!areas.is_empty()).then_some(areas)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn covers_fractional_edges_with_disjoint_aligned_tiles_and_clips_last_row() {
        let source = [
            Rect::new(-13., -2., 16., 28.),
            Rect::new(62.9998, 14.2, 1.0003, 9.),
            Rect::new(2046., 1078., 4., 9.),
            Rect::ZERO,
        ];
        let areas = regions(2047, 1079, source.into_iter()).unwrap();
        let mut seen = vec![false; 2047 * 1079];
        for rect in &areas {
            assert!(rect.right() <= 2047. && rect.bottom() <= 1079.);
            for y in rect.y as usize..rect.bottom() as usize {
                for x in rect.x as usize..rect.right() as usize {
                    assert!(!core::mem::replace(&mut seen[y * 2047 + x], true));
                }
            }
        }
        for (x, y) in [(0, 0), (3, 26), (64, 16), (2046, 1078)] {
            assert!(seen[y * 2047 + x]);
        }
        assert!(!seen[400 * 2047 + 600]);
        assert!(regions(4097, 1, source.into_iter()).is_none());
        assert!(regions(300, 2161, source.into_iter()).is_none());
        let dense = Rect::new(0., 0., 2048., 2048.);
        assert_eq!(regions(2048, 2048, [dense].into_iter()).unwrap(), [dense]);
    }

    #[test]
    fn clips_wide_tiles_through_the_word_boundary_and_last_column() {
        let overlays = [
            Rect::new(2047., 10., 2., 2.),
            Rect::new(3437., 1437., 11., 10.),
        ];
        assert_eq!(regions(3440, 1440, overlays.into_iter()).unwrap(), [
            Rect::new(2016., 0., 64., 16.),
            Rect::new(3424., 1424., 16., 16.),
        ]);
        for area in [Rect::new(0., 0., 4096., 2160.), Rect::new(4094., 2158., 1., 1.)] {
            let damage = regions(4096, 2160, [area].into_iter()).unwrap();
            assert_eq!(damage.len(), 1);
            assert_eq!(damage[0].intersect(&area), area);
            assert_eq!(damage[0].right(), 4096.);
            assert_eq!(damage[0].bottom(), 2160.);
        }
    }
}
