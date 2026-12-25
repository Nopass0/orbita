//! A horizontal swipe on a tab card dismisses it. A vertical pan belongs
//! to the enclosing scroll view. A canceled drag never opens a page.
use crate::{
    anim::Ease,
    geom::Vec2,
    tokens::motion,
    ui::{Ui, id2},
};

#[derive(Default)]
pub(in crate::apps::browser) struct Gesture {
    owner: Option<u64>,
    start: Vec2,
    horizontal: bool,
    canceled: bool,
}

#[derive(Default)]
pub(in crate::apps::browser) struct Drag {
    pub x: f32,
    pub block_click: bool,
    pub commit: bool,
}

impl Gesture {
    pub(in crate::apps::browser) fn track(
        &mut self,
        ui: &mut Ui,
        key: u64,
        pressed: bool,
        width: f32,
    ) -> Drag {
        let motion_key = id2(key, 0x8445);
        if pressed {
            *self = Self {
                owner: Some(key),
                start: ui.mouse,
                ..Default::default()
            };
        }
        if self.owner != Some(key) {
            return Drag {
                x: ui.anim(motion_key, 0., motion::FAST, Ease::Out),
                ..Default::default()
            };
        }
        let delta = ui.mouse.sub(self.start);
        let released = ui.left_released();
        let active = ui.active == Some(key);
        if !active || ui.panning() {
            self.canceled = true;
        }
        if !self.horizontal && !self.canceled && delta.length() > 10. {
            self.horizontal = delta.x.abs() > 1.15 * delta.y.abs();
            self.canceled = !self.horizontal;
        }
        let x = if self.horizontal && !self.canceled {
            delta.x.clamp(-width * 0.87, width * 0.87)
        } else {
            0.
        };
        let block_click = self.horizontal || self.canceled;
        let commit = released
            && self.horizontal
            && !self.canceled
            && delta.x.abs() > (width * 0.38).clamp(48., 96.);
        if !active || released {
            self.owner = None;
        }
        let x = if released && !commit {
            ui.anim(motion_key, 0., motion::FAST, Ease::Out)
        } else {
            ui.anim(motion_key, x, 0., Ease::Out)
        };
        Drag {
            x,
            block_click,
            commit,
        }
    }
}
