//! A final pointer overlay needs its old pixels restored first. The last
//! blur pass has finished reading `res_cap` when we draw that overlay, so a
//! small, clipped part of the existing texture can hold the clean underlay.
//! Previous baked draws are compared in order, while overwriting the same
//! allocation. No hash collisions, CPU pixel downloads or extra GPU textures.

use super::{Frame, Instance, Kind, Vec};

/// In-place replacement with exact prefix comparison. The unvisited tail
/// belongs to the previous frame and must never reach the command encoder.
pub(super) struct Overwrite<T> {
    items: Vec<T>,
    len: usize,
    matching: bool,
}

impl<T: PartialEq> Overwrite<T> {
    pub(super) fn begin(items: Vec<T>, compare: bool) -> Self {
        Self { items, len: 0, matching: compare }
    }

    pub(super) fn push(&mut self, item: T) {
        if let Some(old) = self.items.get_mut(self.len) {
            if self.matching && *old != item {
                self.matching = false;
            }
            *old = item;
        } else {
            self.items.push(item);
            self.matching = false;
        }
        self.len += 1;
    }

    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn prefix_matches(&self) -> bool {
        self.matching
    }

    pub(super) fn finish(mut self) -> Vec<T> {
        self.items.truncate(self.len);
        self.items
    }
}

/// Accept only the explicit final painter overlay. A preview, cached layer,
/// or later drawing operation must follow normal compositing order.
pub(super) fn start(frame: &Frame, from: Option<usize>, size: (u32, u32)) -> Option<usize> {
    let first = from?;
    let tail = frame.instances.get(first..)?;
    let last = frame.batches.last()?;
    if size != (frame.width, frame.height)
        || !(1..=64).contains(&tail.len())
        || last.cache_key != 0
        || last.start as usize > first
        || last.end as usize != frame.instances.len()
        || frame.foreground.as_ref().is_some_and(|range| range.end > first)
        || frame.previews.iter().any(|preview| preview.position >= first)
        || frame.batches[..frame.batches.len() - 1].iter().any(|b| b.end as usize > first)
    {
        return None;
    }
    Some(first)
}

#[derive(Clone, Copy)]
pub(super) struct Underlay {
    pub(super) split: usize,
    pub(super) rect: [u32; 4],
    clear: [f32; 4],
    wall: u32,
    blur: bool,
}

impl Underlay {
    pub(super) fn for_overlay(
        frame: &Frame,
        draws: &[Instance],
        split: usize,
        blur: bool,
    ) -> Option<Self> {
        let mut left = frame.width;
        let mut top = frame.height;
        let mut right = 0;
        let mut bottom = 0;
        for item in draws.get(split..)? {
            let kind = item.params[0];
            let [x, y, w, h] = item.rect;
            if (kind != Kind::Path as u32 as f32 && kind != Kind::Rect as u32 as f32)
                || !item.rect.iter().all(|v| v.is_finite())
                || !(0.0..=256.0).contains(&w)
                || !(0.0..=256.0).contains(&h)
            {
                return None;
            }
            // pack_quad expands rectangles by one physical pixel on each
            // side. Include it even when the pointer crosses a screen edge.
            left = left.min((x - 1.) as u32);
            top = top.min((y - 1.) as u32);
            right = right.max(((x + w + 2.) as u32).min(frame.width));
            bottom = bottom.max(((y + h + 2.) as u32).min(frame.height));
        }
        let width = right.checked_sub(left)?;
        let height = bottom.checked_sub(top)?;
        if !(1..=256).contains(&width) || !(1..=256).contains(&height) {
            return None;
        }
        Some(Self {
            split,
            rect: [left, top, width, height],
            clear: frame.clear,
            wall: frame.batches.iter().find(|b| b.cache_key != 0).map_or(0, |b| b.cache_key),
            blur,
        })
    }

    pub(super) fn compatible(&self, other: &Self) -> bool {
        self.split == other.split
            && self.clear == other.clear
            && self.wall == other.wall
            && self.blur == other.blur
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::vec;
    use orbita_ui::gfx::Batch;

    #[test]
    fn replacing_draws_compares_only_the_processed_prefix_and_truncates() {
        let mut list = Overwrite::begin(vec![1, 2, 3], true);
        list.push(1);
        assert!(list.prefix_matches());
        list.push(7);
        assert!(!list.prefix_matches());
        assert_eq!(list.finish(), [1, 7]);
    }

    #[test]
    fn rejects_later_draws_and_clips_partially_visible_edges() {
        let mut f = Frame {
            width: 120,
            height: 80,
            instances: vec![Instance { rect: [-3.5, 64., 24., 26.], ..Default::default() }],
            batches: vec![Batch { end: 1, ..Default::default() }],
            ..Default::default()
        };
        assert_eq!(start(&f, Some(0), (120, 80)), Some(0));
        assert_eq!(Underlay::for_overlay(&f, &f.instances, 0, false).unwrap().rect, [0, 63, 22, 17]);
        f.foreground = Some(0..1);
        assert_eq!(start(&f, Some(0), (120, 80)), None);
        f.foreground = None;
        f.batches[0].cache_key = 1;
        assert_eq!(start(&f, Some(0), (120, 80)), None);
        f.batches[0].cache_key = 0;
        f.batches.push(Batch { start: 1, end: 1, ..Default::default() });
        assert_eq!(start(&f, Some(0), (120, 80)), None);
        for rect in [
            [f32::NAN, 1., 1., 1.],
            [22., 2., 420., 1.],
            [400., 260., 34., 25.],
        ] {
            f.instances[0].rect = rect;
            assert!(Underlay::for_overlay(&f, &f.instances, 0, true).is_none());
        }
    }
}
