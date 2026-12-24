//! Work on visible rows first. A failed decode is also a cache entry so a
//! damaged file cannot trigger another read every frame.

use super::{AppCx, ExplorerApp, Thumb, join_path, thumbnail};
use crate::geom::Rect;
use alloc::collections::BTreeMap;
use core::ops::Range;

// At most 32 BGRA thumbnails of 96×60 pixels, i.e. 720 KiB of pixel storage.
const MAX_CARDS: usize = 32;
const MAX_FILE: u64 = 1024 * 1024;

#[derive(Default)]
pub(super) struct Previews(BTreeMap<usize, Option<Thumb>>);

impl Previews {
    pub(super) fn get(&self, index: usize) -> Option<&Thumb> {
        self.0.get(&index)?.as_ref()
    }
}

fn visible(len: usize, columns: usize, pitch: f32, height: f32, offset: f32) -> Range<usize> {
    let start = (offset / pitch) as usize;
    let end = crate::math::ceil((offset + height) / pitch) as usize;
    (start * columns).min(len)..(end * columns).min(len)
}

impl ExplorerApp {
    /// Return the scroll offset and the only entries needed for this frame.
    pub(super) fn viewport(
        &mut self,
        cx: &mut AppCx,
        id: u64,
        area: Rect,
        columns: usize,
        pitch: f32,
    ) -> (f32, Range<usize>) {
        if core::mem::take(&mut self.reveal_selection)
            && let Some(index) = self.selected
        {
            let top = (index / columns) as f32 * pitch;
            self.scroll = self.scroll.min(top).max(top + pitch - area.h);
        }
        let content = self.entries.len().div_ceil(columns) as f32 * pitch;
        let off = cx.ui.scroll(id, area, content, &mut self.scroll);
        let cells = visible(self.entries.len(), columns, pitch, area.h, off);
        let cache = &mut self.thumbnails.0;
        let wanted = self.selected.filter(|i| cells.contains(i)).into_iter().chain(cells.clone()).find(|i| {
            let e = &self.entries[*i];
            !e.is_dir
                && e.size <= MAX_FILE
                && !cache.contains_key(i)
                && e.name.rsplit_once('.').is_some_and(|(_, ext)| {
                    ["png", "jpg", "jpeg"].iter().any(|suffix| ext.eq_ignore_ascii_case(suffix))
                })
        });
        if let Some(index) = wanted {
            // A viewport bigger than the cache must converge. Do not cycle
            // through visible cards while the user is idle.
            if cache.len() == MAX_CARDS {
                let Some(victim) = cache.keys().copied().find(|i| !cells.contains(i)) else {
                    return (off, cells);
                };
                cache.remove(&victim);
            }
            cx.ui.anims.mark_active();
            let input = &cx.ui.input;
            if input.buttons.0 == 0
                && input.wheel.y == 0.0
                && input.keys.is_empty()
                && input.text.is_empty()
                && (self.scroll - off).abs() < 0.5
                && !cx.ui.panning()
                && !cx.ui.left_released()
                && cx.ui.popup.is_none()
            {
                let path = join_path(&self.path, &self.entries[index].name);
                cache.insert(index, thumbnail(cx.sys, &path));
            }
        }
        (off, cells)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_partial_row_includes_only_its_real_cells() {
        assert_eq!(visible(100_000, 3, 120., 240., 120.), 3..9);
        assert_eq!(visible(7, 3, 120., 240., 1.), 0..7);
        assert_eq!(visible(7, 3, 120., 240., 800.), 7..7);
        assert_eq!(visible(24, 1, 38., 40., 37.), 0..3);
    }
}
