//! The pinned, read-only Telegram preview has no tray or persistent session.
//! Its client-drawn close button needs to dismiss the host view even if Qt
//! consumes the request to keep a tray process alive. Other clients, including
//! installed Telegram, retain their own lifecycle and unmodified input.
use super::pointer::Input;
use alloc::rc::Rc;

#[derive(Default)]
pub(super) struct PreviewClose {
    press: Option<Rc<(u32, u32)>>,
}

impl PreviewClose {
    pub fn cancel(&mut self) {
        self.press = None;
    }

    /// The known Qt title strip is in surface units, excluding the exterior
    /// shadow. Reserve its edges for resize, never hit-test screen pixels.
    pub fn released(&mut self, owner: &Rc<(u32, u32)>, x: u16, y: u16, input: Input) -> bool {
        let inside = owner.0 >= 220 && owner.1 > 64
            && (5..24).contains(&y)
            && (5..=34).contains(&owner.0.saturating_sub(u32::from(x)));
        match input {
            Input::Press => self.press = inside.then(|| owner.clone()),
            Input::Release => {
                return self.press.take().is_some_and(|p| inside && Rc::ptr_eq(&p, owner));
            }
            Input::Move if !inside => self.cancel(),
            _ => {}
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_complete_click_inside_the_same_active_caption_can_close_the_preview() {
        let mut hit = PreviewClose::default();
        for width in [340, 720, 1280] {
            let frame = Rc::new((width, 500));
            let x = width as u16 - 18;
            assert!(!hit.released(&frame, x, 12, Input::Release));
            for (px, py) in [(0, 0), (x, 24), (x, 4), (x - 36, 12), (x + 17, 12)] {
                assert!(!hit.released(&frame, px, py, Input::Press));
                assert!(!hit.released(&frame, x, 12, Input::Release));
            }
            hit.released(&frame, x, 12, Input::Press);
            assert!(!hit.released(&Rc::new(*frame), x, 12, Input::Release));
            hit.released(&frame, x, 12, Input::Press);
            hit.released(&frame, x, 25, Input::Move);
            assert!(!hit.released(&frame, x, 12, Input::Release));
            hit.released(&frame, x, 12, Input::Press);
            assert!(hit.released(&frame, x - 1, 13, Input::Release));
            assert!(!hit.released(&frame, x, 12, Input::Release));
        }
    }
}
