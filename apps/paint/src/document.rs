//! Persistent 16 px tiles. A drag shares untouched tiles with its undo
//! state, including transparent ones. No full-size framebuffer per gesture.
mod composite;
mod tools;
pub(crate) use composite::Composite;
pub(crate) use tools::{Point, Tool};

use std::collections::VecDeque;
use std::rc::Rc;
pub(crate) const WIDTH: usize = 640;
pub(crate) const HEIGHT: usize = 416;
pub(crate) const MAX_LAYERS: usize = 6;
const TILE: usize = 16;
const TILES: usize = WIDTH * HEIGHT / (TILE * TILE);
const HISTORY: usize = 40;
const MAX_EXTRA: usize = 4 << 20;
type Pixels = [u32; TILE * TILE];

/// Unassociated straight alpha: low to high bytes red, green, blue, alpha.
pub(crate) fn rgba(rgb: [u8; 3], a: u8) -> u32 {
    u32::from_le_bytes([rgb[0], rgb[1], rgb[2], a])
}

fn over(bottom: u32, top: u32, opacity: u8) -> u32 {
    let a = ((top >> 24) * u32::from(opacity) + 127) / 255;
    if a == 0 {
        return bottom;
    }
    if a == 255 {
        return top;
    }
    let b = (bottom >> 24) * (255 - a);
    let alpha = a * 255 + b;
    let mut result = ((alpha + 127) / 255) << 24;
    for shift in [0, 8, 16] {
        let c = ((top >> shift) & 255) * a * 255 + ((bottom >> shift) & 255) * b;
        result |= ((c + alpha / 2) / alpha) << shift;
    }
    result
}

fn on_paper(pixel: u32) -> [u8; 3] {
    let [r, g, b, _] = over(u32::MAX, pixel, 255).to_le_bytes();
    [r, g, b]
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Layer {
    pub(crate) opaque: u8,
    pub(crate) visible: bool,
    tiles: Vec<Option<Rc<Pixels>>>,
}
impl Layer {
    pub(crate) fn empty() -> Self {
        Self {
            opaque: 255,
            visible: true,
            tiles: vec![None; TILES],
        }
    }
    fn index(x: usize, y: usize) -> (usize, usize) {
        (
            (y / TILE) * (WIDTH / TILE) + x / TILE,
            (y % TILE) * TILE + x % TILE,
        )
    }
    pub(crate) fn get(&self, x: usize, y: usize) -> u32 {
        if x >= WIDTH || y >= HEIGHT {
            return 0;
        }
        let (i, k) = Self::index(x, y);
        self.tiles[i].as_ref().map_or(0, |t| t[k])
    }
    pub(crate) fn put(&mut self, x: usize, y: usize, color: u32) {
        if x >= WIDTH || y >= HEIGHT || self.get(x, y) == color {
            return;
        }
        let (i, k) = Self::index(x, y);
        let tile = self.tiles[i].get_or_insert_with(|| Rc::new([0; TILE * TILE]));
        Rc::make_mut(tile)[k] = color;
    }
    fn compact(&mut self) {
        for slot in &mut self.tiles {
            if slot
                .as_ref()
                .is_some_and(|t| Rc::strong_count(t) == 1 && t.iter().all(|&c| c == 0))
            {
                *slot = None;
            }
        }
    }
}

/// Back-to-front layer order. The background is transparent on export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Document {
    pub(crate) layers: Vec<Layer>,
    pub(crate) current: usize,
}
impl Default for Document {
    fn default() -> Self {
        Self {
            layers: vec![Layer::empty()],
            current: 0,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edit {
    New,
    Duplicate,
    Toggle,
    Raise,
    Lower,
    Remove,
    Clear,
    Fade(i16),
    Merge,
}
impl Document {
    pub(crate) fn pixel(&self, x: usize, y: usize) -> u32 {
        self.layers
            .iter()
            .filter(|l| l.visible && l.opaque != 0)
            .fold(0, |c, l| over(c, l.get(x, y), l.opaque))
    }
    pub(crate) fn paper(&self, x: usize, y: usize) -> [u8; 3] {
        on_paper(self.pixel(x, y))
    }
    pub(crate) fn selected(&self) -> &Layer {
        &self.layers[self.current]
    }
    pub(crate) fn layer_mut(&mut self) -> &mut Layer {
        &mut self.layers[self.current]
    }
    fn edit(&mut self, op: Edit) -> bool {
        let i = self.current;
        let n = self.layers.len();
        match op {
            Edit::New | Edit::Duplicate if n < MAX_LAYERS => {
                let layer = if op == Edit::New {
                    Layer::empty()
                } else {
                    self.layers[i].clone()
                };
                self.layers.insert(i + 1, layer);
                self.current += 1;
            }
            Edit::Toggle => self.layers[i].visible = !self.layers[i].visible,
            Edit::Fade(delta) => {
                let old = self.layers[i].opaque;
                let next = i16::from(old).saturating_add(delta).clamp(0, 255) as u8;
                if old == next {
                    return false;
                }
                self.layers[i].opaque = next;
            }
            Edit::Raise if i + 1 < n => {
                self.layers.swap(i, i + 1);
                self.current += 1;
            }
            Edit::Lower if i > 0 => {
                self.layers.swap(i - 1, i);
                self.current -= 1;
            }
            Edit::Remove if n > 1 => {
                self.layers.remove(i);
                self.current = i.min(n - 2);
            }
            Edit::Clear if self.layers[i].tiles.iter().any(Option::is_some) => {
                self.layers[i].tiles.fill(None);
            }
            Edit::Merge if i > 0 && self.layers[i].visible && self.layers[i - 1].visible => {
                let upper = self.layers.remove(i);
                let lower = &mut self.layers[i - 1];
                for y in 0..HEIGHT {
                    for x in 0..WIDTH {
                        let back = over(0, lower.get(x, y), lower.opaque);
                        lower.put(x, y, over(back, upper.get(x, y), upper.opaque));
                    }
                }
                lower.opaque = 255;
                lower.compact();
                self.current -= 1;
            }
            _ => return false,
        }
        true
    }
    // Count only tiles owned by the older snapshot and absent from the
    // next one. Reordering layers or cloning a layer can retain all tiles.
    fn cost(&self, newer: &Document) -> usize {
        let tables = self.layers.len() * TILES * std::mem::size_of::<Option<Rc<Pixels>>>();
        let mut count = 0;
        for l in &self.layers {
            for (i, tile) in l.tiles.iter().enumerate() {
                if let Some(t) = tile
                    && !newer
                        .layers
                        .iter()
                        .any(|next| next.tiles[i].as_ref().is_some_and(|x| Rc::ptr_eq(t, x)))
                {
                    count += 1;
                }
            }
        }
        tables + count * (std::mem::size_of::<Pixels>() + 16)
    }
}

/// History includes layer edits as well as a whole brush gesture per step.
pub(crate) struct History {
    pub(crate) doc: Document,
    undo: VecDeque<(Document, usize)>,
    redo: VecDeque<(Document, usize)>,
    extra: usize,
}
impl History {
    pub(crate) fn new(doc: Document) -> Self {
        Self {
            doc,
            undo: VecDeque::new(),
            redo: VecDeque::new(),
            extra: 0,
        }
    }
    pub(crate) fn edit(&mut self, op: Edit) -> bool {
        let before = self.doc.clone();
        if !self.doc.edit(op) {
            return false;
        }
        self.record(before)
    }
    pub(crate) fn record(&mut self, before: Document) -> bool {
        self.doc.layer_mut().compact();
        if self.doc == before {
            return false;
        }
        for (_, n) in self.redo.drain(..) {
            self.extra -= n;
        }
        let n = before.cost(&self.doc);
        self.extra += n;
        self.undo.push_back((before, n));
        self.trim();
        true
    }
    fn trim(&mut self) {
        while self.undo.len() + self.redo.len() > HISTORY || self.extra > MAX_EXTRA {
            let item = if self.undo.len() >= self.redo.len() {
                self.undo.pop_front()
            } else {
                self.redo.pop_front()
            };
            let Some((_, n)) = item else {
                break;
            };
            self.extra -= n;
        }
    }
    pub(crate) fn back(&mut self, redo: bool) -> bool {
        let (source, dest) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        let Some((newer, old_cost)) = source.pop_back() else {
            return false;
        };
        let cost = self.doc.cost(&newer);
        self.extra = self.extra - old_cost + cost;
        dest.push_back((std::mem::replace(&mut self.doc, newer), cost));
        self.trim();
        true
    }
    pub(crate) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub(crate) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn opacity_order_visibility_and_history_are_independent() {
        let mut h = History::new(Document::default());
        let red = rgba([255, 0, 0], 255);
        let blue = rgba([0, 0, 255], 255);
        h.doc.layer_mut().put(5, 6, red);
        assert!(h.edit(Edit::Duplicate));
        h.doc.layer_mut().put(5, 6, blue);
        assert_eq!(h.doc.layers[0].get(5, 6), red);
        assert!(h.edit(Edit::Fade(-127)));
        let mixed = h.doc.pixel(5, 6);
        assert_eq!(mixed, rgba([127, 0, 128], 255));
        assert!(h.edit(Edit::Toggle));
        assert_eq!(h.doc.pixel(5, 6), red);
        assert!(h.back(false));
        assert!(h.edit(Edit::Lower));
        assert_eq!(h.doc.pixel(5, 6), red);
        assert!(h.edit(Edit::Raise));
        assert!(h.edit(Edit::Merge));
        assert_eq!(h.doc.layers.len(), 1);
        assert_eq!(h.doc.pixel(5, 6), mixed);
        assert!(h.back(false));
        assert_eq!(h.doc.layers.len(), 2);
        assert!(h.back(true));
        assert!(!h.edit(Edit::Remove));
        assert!(!h.edit(Edit::Merge));
    }
    #[test]
    fn history_and_layer_counts_are_bounded_and_new_edits_fork_history() {
        let mut h = History::new(Document::default());
        for _ in 1..MAX_LAYERS {
            assert!(h.edit(Edit::New));
        }
        assert!(!h.edit(Edit::Duplicate));
        for _ in 0..55 {
            assert!(h.edit(Edit::Toggle));
        }
        assert!(h.undo.len() <= HISTORY && h.extra <= MAX_EXTRA);
        assert!(h.back(false) && h.can_redo());
        assert!(h.edit(Edit::Remove));
        assert!(!h.back(true));
        assert!(!h.doc.layers.is_empty());
    }
}
