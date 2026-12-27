//! RGB preview over white paper. Allocate each band of 16 scanlines only
//! when it receives ink. A blank drawing shares one white scanline.
use super::{Document, HEIGHT, MAX_LAYERS, Pixels, TILE, TILES, WIDTH, on_paper, over};
use std::rc::{Rc, Weak};

const COLUMNS: usize = WIDTH / TILE;
const STRIDE: usize = WIDTH * 3;

/// Ordered contributors to one tile. Weak references prevent address reuse
/// and force Rc::make_mut to detach even during a drag with no other owner.
/// They don't keep a tile alive for Layer::compact or history accounting.
#[derive(Default)]
struct Sources {
    tiles: [Weak<Pixels>; MAX_LAYERS],
    opacity: [u8; MAX_LAYERS],
}

impl Sources {
    fn matches<'a>(&self, layers: impl Iterator<Item = (&'a Rc<Pixels>, u8)>) -> bool {
        let mut n = 0;
        for (tile, opacity) in layers {
            if self.opacity[n] != opacity || self.tiles[n].as_ptr() != Rc::as_ptr(tile) {
                return false;
            }
            n += 1;
        }
        // Zero opacity never contributes, so it marks the end of the list.
        n == MAX_LAYERS || self.opacity[n] == 0
    }
}

#[derive(Default)]
struct Band {
    rgb: Vec<u8>,
    sources: Vec<Sources>,
}

/// The preview belongs to the view, separate from undo snapshots and RGBA export.
#[derive(Default)]
pub(crate) struct Composite {
    bands: [Band; HEIGHT / TILE],
}

impl Composite {
    /// Return a packed RGB scanline, including untouched white paper.
    pub(crate) fn row(&self, y: usize) -> &[u8] {
        let start = (y % TILE) * STRIDE;
        self.bands[y / TILE]
            .rgb
            .get(start..start + STRIDE)
            .unwrap_or(&[255; STRIDE])
    }

    /// Recompose changed tiles and return the number refreshed.
    pub(crate) fn update(&mut self, doc: &Document) -> usize {
        let visible = doc.layers.iter().filter(|l| l.visible && l.opaque != 0);
        let mut changed = 0;
        for i in 0..TILES {
            let layers = visible
                .clone()
                .filter_map(|l| Some((l.tiles[i].as_ref()?, l.opaque)));
            let band = &mut self.bands[i / COLUMNS];
            let column = i % COLUMNS;
            if band.sources.is_empty() {
                if layers.clone().next().is_none() {
                    continue;
                }
                band.sources.resize_with(COLUMNS, Sources::default);
                band.rgb.resize(STRIDE * TILE, 255);
            }
            let previous = &mut band.sources[column];
            if previous.matches(layers.clone()) {
                continue;
            }
            changed += 1;
            *previous = Sources::default();
            let mut merged = [0; TILE * TILE];
            for (j, (tile, opacity)) in layers.enumerate() {
                previous.tiles[j] = Rc::downgrade(tile);
                previous.opacity[j] = opacity;
                for (out, &pixel) in merged.iter_mut().zip(tile.iter()) {
                    *out = over(*out, pixel, opacity);
                }
            }
            // Apply paper last, just like Document::paper. An empty stack
            // writes white over a tile lost to erasing, hiding or undo.
            let x = column * TILE * 3;
            for (line, pixels) in band
                .rgb
                .chunks_exact_mut(STRIDE)
                .zip(merged.chunks_exact(TILE))
            {
                for (rgb, &pixel) in line[x..].chunks_exact_mut(3).zip(pixels) {
                    rgb.copy_from_slice(&on_paper(pixel));
                }
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Edit, History, Layer, rgba};

    fn check(cache: &mut Composite, doc: &Document, changed: usize) {
        assert_eq!(cache.update(doc), changed);
        for y in 0..HEIGHT {
            for (x, pixel) in cache.row(y).chunks_exact(3).enumerate() {
                assert_eq!(pixel, doc.paper(x, y), "at ({x}, {y})");
            }
        }
        assert_eq!(cache.update(doc), 0);
    }

    #[test]
    fn blank_start_and_in_place_strokes_only_touch_their_tiles() {
        let mut cache = Composite::default();
        let mut doc = Document::default();
        check(&mut cache, &doc, 0);
        assert!(
            cache
                .bands
                .iter()
                .all(|b| b.rgb.is_empty() && b.sources.is_empty())
        );
        doc.layer_mut().put(0, 0, rgba([11, 42, 91], 97));
        check(&mut cache, &doc, 1);
        assert_eq!(cache.bands.iter().filter(|b| !b.rgb.is_empty()).count(), 1);
        assert_eq!(
            Rc::strong_count(doc.selected().tiles[0].as_ref().unwrap()),
            1
        );

        // The ongoing stroke has no undo snapshot owning this new tile.
        doc.layer_mut().put(0, 0, rgba([13, 69, 110], 148));
        check(&mut cache, &doc, 1);
        doc.layer_mut().put(0, 0, 0);
        doc.layer_mut().compact();
        assert!(doc.selected().tiles[0].is_none());
        check(&mut cache, &doc, 1);
    }

    #[test]
    fn sparse_layer_edits_and_history_match_full_composition() {
        let mut cache = Composite::default();
        let mut h = History::new(Document::default());
        let red = rgba([217, 20, 45], 173);
        h.doc.layer_mut().put(WIDTH - 1, HEIGHT - 1, red);
        h.doc.layer_mut().put(23, 9, red);
        check(&mut cache, &h.doc, 2);
        assert!(h.edit(Edit::New));
        check(&mut cache, &h.doc, 0);
        h.doc.layer_mut().put(23, 9, rgba([11, 53, 200], 199));
        check(&mut cache, &h.doc, 1);
        for (edit, changed) in [
            (Edit::Fade(-72), 1),
            (Edit::Lower, 1),
            (Edit::Raise, 1),
            (Edit::Toggle, 1),
            (Edit::Fade(-255), 0),
            (Edit::Toggle, 0),
            (Edit::Fade(178), 1),
            (Edit::Duplicate, 1),
            (Edit::Remove, 1),
            (Edit::Merge, 1),
            (Edit::Clear, 2),
        ] {
            assert!(h.edit(edit));
            check(&mut cache, &h.doc, changed);
        }
        assert!(h.back(false));
        check(&mut cache, &h.doc, 2);
        assert!(h.back(true));
        check(&mut cache, &h.doc, 2);
    }

    #[test]
    fn full_stack_and_replaced_preview_preserve_alpha_rounding() {
        let mut doc = Document::default();
        let mut cache = Composite::default();
        for i in 0..MAX_LAYERS {
            if i != 0 {
                doc.layers.push(Layer::empty());
            }
            let layer = &mut doc.layers[i];
            layer.opaque = 255 - i as u8 * 37;
            for k in 0..TILE * TILE {
                let rgb = [i as u8 * 49, k as u8, 255 - k as u8];
                layer.put(k % TILE, k / TILE, rgba(rgb, k as u8));
            }
        }
        check(&mut cache, &doc, 1);
        let before = doc.clone();
        doc.layer_mut().put(TILE - 1, TILE - 1, 0);
        doc.layer_mut().put(TILE, TILE, rgba([39, 101, 83], 255));
        check(&mut cache, &doc, 2);
        check(&mut cache, &before, 2);
    }
}
