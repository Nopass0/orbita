//! One fixed VirtIO panel. A change in orientation rotates scanout and
//! inverse-maps the tablet as one operation. The physical mode never changes.
use crate::panel::{Bounds, Panel};
use orbita_video::{
    Rect,
    outputs::{Blit, Driver, Layout, Sink},
};

/// Display capabilities of the validated internal panel.
pub fn sink(panel: Panel) -> Sink {
    Sink::fixed("VirtIO · ARM64", Driver::Virtio, panel.width, panel.height)
}

/// Immutable map used by a frame's input and output operations.
pub struct Canvas {
    physical: Panel,
    logical: Panel,
    copy: Option<Blit>,
    rate: u8,
    angle: u16,
}

impl Canvas {
    /// Straight-through portrait mode. No intermediate buffer or samples.
    pub fn portrait(panel: Panel) -> Self {
        Self {
            physical: panel,
            logical: panel,
            copy: None,
            rate: 60,
            angle: 0,
        }
    }

    /// Check the request against the original physical panel. The attached
    /// resource is never resized, even if an application requests a new mode.
    pub fn layout(panel: Panel, next: &Layout) -> Option<Self> {
        next.validate(&[sink(panel)]).ok()?;
        let screen = next.screen(0)?;
        let (width, height) = next.size();
        let copy = if screen.rotation != 0 || screen.scale != 100 {
            Some(Blit::new(screen, next.source(0)?)?)
        } else {
            None
        };
        Some(Self {
            physical: panel,
            logical: Panel { width, height },
            copy,
            rate: screen.limit(),
            angle: screen.rotation,
        })
    }

    /// Display dimensions before rotation, in device pixels.
    pub fn physical(&self) -> Panel {
        self.physical
    }
    /// Canvas extent, in pixels before the shell scale is applied.
    pub fn logical(&self) -> Panel {
        self.logical
    }
    /// Active composition limit, from the validated display request.
    pub fn fps(&self) -> u8 {
        self.rate
    }
    /// Clockwise orientation in degrees.
    pub fn angle(&self) -> u16 {
        self.angle
    }
    /// True if the renderer can use the device backing memory directly.
    pub fn direct(&self) -> bool {
        self.copy.is_none()
    }

    /// Project a physical tablet pixel through the same plan that sends
    /// its content to the scanout. Reject nonfinite and off-panel touches.
    pub fn pointer(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        let w = self.physical.width as f32;
        let h = self.physical.height as f32;
        if !(0.0..w).contains(&x) || !(0.0..h).contains(&y) {
            return None;
        }
        let Some(map) = &self.copy else {
            return Some((x, y));
        };
        let (cx, cy) = map.pointer((x + 0.5) / w, (y + 0.5) / h)?;
        Some((cx as f32, cy as f32))
    }

    /// Copy a changed area of the intermediate image in landscape mode.
    /// In direct mode the backing image already contains these pixels.
    pub fn present(&self, src: &[u32], dst: &mut [u32], dirty: Bounds) -> Option<Bounds> {
        self.logical.offset(dirty)?;
        if dst.len() < self.physical.width as usize * self.physical.height as usize {
            return None;
        }
        let Some(map) = &self.copy else {
            return Some(dirty);
        };
        let area = Rect::new(
            dirty.x as usize,
            dirty.y as usize,
            dirty.w as usize,
            dirty.h as usize,
        );
        let w = self.logical.width as usize;
        if src.len() < w * self.logical.height as usize {
            return None;
        }
        let r = map.copy_band(src, w, 0, &[], area, dst)?;
        Some(Bounds {
            x: r.x as u32,
            y: r.y as u32,
            w: r.width as u32,
            h: r.height as u32,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_orientations_map_damage_back_to_the_same_touch() {
        let panel = Panel::new(480, 1040).unwrap();
        let screens = [sink(panel)];
        let base = Layout::initial(&screens).unwrap();
        for (angle, x, y) in [(90, 418, 49), (180, 430, 978), (270, 61, 990)] {
            let rotated = base
                .edit(&screens, 0, |d| {
                    d.rotation = angle;
                    d.fps = 30;
                })
                .unwrap();
            let view = Canvas::layout(panel, &rotated).unwrap();
            assert_eq!(view.fps(), 30);
            assert!(!view.direct());
            assert_eq!(view.pointer(x as f32, y as f32), Some((49., 61.)));
            assert_eq!(view.pointer(480., 0.), None);
            assert_eq!(view.pointer(0., f32::NAN), None);
            let width = view.logical().width as usize;
            let mut canvas = std::vec![0u32;480*1040];
            let mut screen = canvas.clone();
            canvas[61 * width + 49] = 0xff2288aa;
            let dirty = Bounds {
                x: 49,
                y: 61,
                w: 1,
                h: 1,
            };
            let shown = view.present(&canvas, &mut screen, dirty).unwrap();
            assert!(shown.x <= x && shown.y <= y && x < shown.x + shown.w && y < shown.y + shown.h);
            assert_eq!(screen[(y * 480 + x) as usize], 0xff2288aa);
            assert_eq!(screen.iter().filter(|v| **v != 0).count(), 1);
            assert!(view.present(&[], &mut screen, dirty).is_none());
        }
    }

    #[test]
    fn a_mode_or_extent_change_cannot_retarget_the_physical_device() {
        let panel = Panel::new(480, 1040).unwrap();
        let mut mode = Layout::initial(&[sink(panel)]).unwrap();
        let view = Canvas::layout(panel, &mode).unwrap();
        assert!(view.direct());
        assert_eq!(view.angle(), 0);
        assert_eq!(view.pointer(1., 1039.), Some((1., 1039.)));
        let mut screen = std::vec![0xffabcdef;480*1040];
        let dirty = Bounds {
            x: 477,
            y: 1020,
            w: 3,
            h: 20,
        };
        assert_eq!(view.present(&[], &mut screen, dirty), Some(dirty));
        assert!(
            view.present(&[], &mut screen, Bounds { w: 4, ..dirty })
                .is_none()
        );
        mode.screens[0].mode.width = 844;
        assert!(Canvas::layout(panel, &mode).is_none());
    }
}
