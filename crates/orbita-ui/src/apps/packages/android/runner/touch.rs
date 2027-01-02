//! Custom Views receive one primary pointer, confined to the pixels
//! presented for that View. No system coordinates or overlay hits escape.
use super::*;
use orbita_apk::TouchAction;

#[derive(Default)]
pub(super) struct Gesture {
    surface: Option<(usize, u64)>,
    previous: Option<[f32; 2]>,
    last_frame: Option<f64>,
}

impl Gesture {
    pub(super) fn begin(&mut self) {
        self.surface = None;
    }

    pub(super) fn visible(&self) -> bool {
        self.surface.is_some()
    }

    pub(super) fn input(
        &mut self,
        cx: &mut AppCx,
        app: &Activity,
        widget: (usize, u64),
        area: Rect,
        clip: Rect,
        unobstructed: bool,
    ) -> Option<Event> {
        use TouchAction::*;
        let (id, key) = widget;
        let visible = area.intersect(&clip);
        if !cx.focused || visible.is_empty() {
            return None;
        }
        self.surface = Some(widget);
        if !app.accepts_touch(id) {
            self.previous = None;
            return None;
        }
        let hit = if unobstructed {
            cx.ui.interact(key, visible)
        } else {
            Default::default()
        };
        let captured = app.touch_captured(id);
        let action = if captured && (!hit.hovered || hit.pressed) {
            Cancel
        } else if hit.pressed {
            Down
        } else if !captured {
            return None;
        } else if hit.clicked {
            Up
        } else if hit.down {
            Move
        } else {
            Cancel
        };
        let point = [
            (cx.ui.mouse.x - area.x) / area.w,
            (cx.ui.mouse.y - area.y) / area.h,
        ];
        let inside = point.iter().all(|v| (0.0..1.0).contains(v));
        let action = if inside {
            action
        } else if captured {
            Cancel
        } else {
            return None;
        };
        if action == Move && self.previous == Some(point) {
            return None;
        }
        self.previous = matches!(action, Down | Move).then_some(point);
        let position = if action == Cancel { [0.; 2] } else { point };
        Some(Event::Touch(id, action, position))
    }
}

impl Editors {
    pub(in crate::apps::packages::android) fn touch(
        &mut self,
        cx: &mut AppCx,
        app: &mut Activity,
        id: usize,
        action: TouchAction,
        point: [f32; 2],
    ) -> Result<(), Error> {
        let Some((owner, key)) = self.gesture.surface else {
            return Ok(());
        };
        if self.menu_scroll.is_some()
            || !cx.focused
            || owner != id
            || (action != TouchAction::Cancel && cx.ui.active != Some(key))
        {
            app.release_touch();
            return Ok(());
        }
        let consumed = app.touch(id, action, point)?;
        if consumed && action == TouchAction::Down {
            // Let an unconsumed DOWN remain available to the scroll area.
            cx.ui.capture_gesture(key);
        }
        cx.ui.anims.mark_active();
        Ok(())
    }
}

impl Android {
    // Run after layout identified the visible surface, before dispatching
    // new pointer input. A post issued by this frame waits for the next tick.
    pub(in crate::apps::packages::android) fn paint_posted(
        &mut self,
        cx: &mut AppCx,
    ) -> Result<(), Error> {
        let Page::Running {
            activity, editors, ..
        } = &mut self.page
        else {
            return Ok(());
        };
        let now = cx.ui.now;
        if !cx.focused
            || !now.is_finite()
            || editors.menu_scroll.is_some()
            || self.web.is_some()
            || self.link.is_some()
            || self.offer.is_some()
            || self.web_prompt.is_some()
        {
            activity.release_touch();
            return Ok(());
        }
        let Some(id) = activity.posted_view() else {
            return Ok(());
        };
        let gesture = &mut editors.gesture;
        if !gesture.surface.is_some_and(|(shown, _)| shown == id) {
            return Ok(());
        }
        cx.ui.anims.mark_active();
        if now < self.armed_at
            || gesture
                .last_frame
                .is_some_and(|t| (0.0..1. / 60.).contains(&(now - t)))
        {
            return Ok(());
        }
        if self
            .receiver
            .as_ref()
            .and_then(|r| r.current_id(cx.sys))
            .is_none()
        {
            return Err(Error::Changed);
        }
        if activity.draw_posted(id)? {
            gesture.last_frame = Some(now);
        }
        Ok(())
    }
}
