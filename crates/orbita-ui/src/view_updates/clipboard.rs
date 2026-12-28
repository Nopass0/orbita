//! Clipboard data follows one focused keyboard event. The text is captured
//! synchronously on the desktop, before the next clipboard value can arrive.
use super::Mailbox;
use crate::clipboard::{Clipboard, ImagePaste, PaintTarget};
use alloc::{boxed::Box, string::String, sync::Arc, vec::Vec};
use orbita_abi::{
    nr::VIEW_COPY_LIMIT,
    window::{CanvasInput, CanvasKey},
};

#[derive(Default)]
pub(super) enum Access {
    #[default]
    None,
    Copy,
    Paste(String),
    Image(Box<ImagePaste>, bool),
    TooLarge,
}

/// An ordinary window action or a physical keyboard event with a one-shot
/// permission. A numeric action alone can never grant clipboard access.
pub struct WindowEvent {
    pub(crate) word: u64,
    pub(super) access: Access,
}

impl From<u64> for WindowEvent {
    fn from(word: u64) -> Self {
        Self {
            word,
            access: Access::None,
        }
    }
}

impl WindowEvent {
    pub(crate) fn paint_keyboard(
        input: CanvasInput,
        clipboard: &Clipboard,
        target: &Arc<PaintTarget>,
    ) -> Option<Self> {
        if matches!(
            input,
            CanvasInput::Key {
                key: CanvasKey::Letter('v'),
                ctrl: true,
                shift: true,
            }
        ) {
            let access = ImagePaste::capture(clipboard, target)
                .map_or(Access::None, |grant| Access::Image(Box::new(grant), false));
            return Some(Self {
                word: input.encode()?,
                access,
            });
        }
        Self::keyboard(input, clipboard.text())
    }

    pub(crate) fn keyboard(input: CanvasInput, current: &str) -> Option<Self> {
        let word = input.encode()?;
        let access = match input {
            CanvasInput::Key {
                key: CanvasKey::Letter('c' | 'x'),
                ctrl: true,
                shift: false,
            } => Access::Copy,
            CanvasInput::Key {
                key: CanvasKey::Letter('v'),
                ctrl: true,
                ..
            } => {
                if current.len() <= VIEW_COPY_LIMIT {
                    Access::Paste(current.into())
                } else {
                    Access::TooLarge
                }
            }
            _ => Access::None,
        };
        Some(Self { word, access })
    }
}

/// Why an application cannot receive a complete paste.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteError {
    /// No paste gesture is being handled by this window.
    Unavailable,
    /// The complete payload does not fit. No prefix is returned.
    TooLarge,
}

impl Mailbox {
    /// Check for a focused copy or cut. This does not authorize opening an
    /// application, changing a setting, or reading any clipboard data.
    pub fn copy_permitted(&self) -> bool {
        matches!(self.delivered_access, Access::Copy)
    }

    /// Discard the clipboard operation associated with this input.
    pub fn finish_clipboard(&mut self) {
        self.delivered_access = Access::None;
    }

    /// Report the size once to the owner of a delivered Ctrl+Shift+V.
    /// A second query or a different owner invalidates the event.
    pub fn paste_png_len(&mut self, owner: u32, window: u64) -> Option<usize> {
        let Access::Image(grant, false) = core::mem::take(&mut self.delivered_access) else {
            return None;
        };
        let size = grant.image(owner, window)?.len();
        self.delivered_access = Access::Image(grant, true);
        Some(size)
    }

    /// Consume the gesture, including on an incorrect capacity. Revalidate
    /// focus and the original image immediately before returning whole bytes.
    pub fn take_paste_png(
        &mut self,
        owner: u32,
        window: u64,
        capacity: usize,
    ) -> Result<Arc<Vec<u8>>, PasteError> {
        let Access::Image(grant, true) = core::mem::take(&mut self.delivered_access) else {
            return Err(PasteError::Unavailable);
        };
        let bytes = grant.image(owner, window).ok_or(PasteError::Unavailable)?;
        if bytes.len() != capacity {
            return Err(PasteError::TooLarge);
        }
        Ok(bytes)
    }

    /// Consume the snapshot accompanying the delivered Ctrl+V key press.
    /// No later clipboard change is observable through this request.
    pub fn take_paste(&mut self, capacity: usize) -> Result<String, PasteError> {
        match core::mem::take(&mut self.delivered_access) {
            Access::Paste(text) if text.len() <= capacity => Ok(text),
            Access::Paste(_) | Access::TooLarge => Err(PasteError::TooLarge),
            _ => Err(PasteError::Unavailable),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PasteError::*;

    fn key(letter: char, payload: &str) -> WindowEvent {
        WindowEvent::keyboard(
            CanvasInput::Key {
                key: CanvasKey::Letter(letter),
                ctrl: true,
                shift: false,
            },
            payload,
        )
        .unwrap()
    }
    #[test]
    fn permission_stays_with_delivery_even_when_next_paste_is_already_queued() {
        let mut b = Mailbox::default();
        b.poll_client(None, || Some(key('v', "Бриз")));
        assert_eq!(b.take_paste(50), Err(Unavailable));
        b.take(1).unwrap();
        b.poll_client(None, || Some(key('v', "Later")));
        assert_eq!(b.take_paste(8).as_deref(), Ok("Бриз"));
        assert_eq!(b.take_paste(8), Err(Unavailable));
        b.take(2).unwrap();
        assert_eq!(b.take_paste(4), Err(TooLarge));
        assert_eq!(b.take_paste(50), Err(Unavailable));
    }
    #[test]
    fn numeric_actions_close_timeout_and_other_windows_have_no_access() {
        let mut a = Mailbox::default();
        let mut b = Mailbox::default();
        let word = key('v', "A").word;
        a.poll_timed(true, None, || Some(word));
        a.take(0).unwrap();
        assert_eq!(a.take_paste(9), Err(Unavailable));
        a.poll_client(None, || Some(key('v', "A")));
        a.take(0).unwrap();
        assert_eq!(b.take_paste(9), Err(Unavailable));
        a.wait(1, 1);
        assert_eq!(a.take_paste(9), Err(Unavailable));
        a.poll_client(None, || Some(key('v', "late")));
        a.poll(false, || None);
        assert_eq!(a.take(4), Some(u64::MAX));
        assert_eq!(a.take_paste(9), Err(Unavailable));
    }
    #[test]
    fn copy_and_paste_are_exclusive_and_never_grant_a_later_event() {
        let mut b = Mailbox::default();
        for c in ['x', 'c', 's'] {
            b.poll_client(None, || Some(key(c, "private")));
            b.take(0).unwrap();
            assert_eq!(b.copy_permitted(), c != 's');
            b.finish_clipboard();
            assert!(!b.copy_permitted());
            assert_eq!(b.take_paste(9), Err(Unavailable));
        }
        let large = "🌍".repeat(VIEW_COPY_LIMIT / 4 + 1);
        b.poll_client(None, || Some(key('v', &large)));
        b.take(0).unwrap();
        assert!(!b.copy_permitted());
        assert_eq!(b.take_paste(usize::MAX), Err(TooLarge));
        b.poll_client(None, || Some(key('v', "")));
        b.take(0).unwrap();
        assert_eq!(b.take_paste(0).as_deref(), Ok(""));
    }

    fn sample(clipboard: &mut Clipboard, pixel: u32) {
        let image = crate::screenshot::SoftwareFrame::new(&[pixel], 1, 1, 1)
            .unwrap()
            .capture((0., 0.), (1., 1.), 1.)
            .unwrap();
        clipboard.set_capture_png(&image).unwrap();
    }

    fn deliver(clipboard: &Clipboard, target: &Arc<PaintTarget>) -> Mailbox {
        let mut b = Mailbox::default();
        let input = CanvasInput::Key {
            key: CanvasKey::Letter('v'),
            ctrl: true,
            shift: true,
        };
        b.poll_client(None, || {
            WindowEvent::paint_keyboard(input, clipboard, target)
        });
        assert_eq!(b.take(1).and_then(CanvasInput::decode), Some(input));
        b
    }

    #[test]
    fn image_grant_requires_exact_owner_window_event_length_and_single_read() {
        let target = Arc::new(PaintTarget {
            owner: 11,
            window: 12,
        });
        let mut clipboard = Clipboard::default();
        sample(&mut clipboard, 0x112233);
        let png = clipboard.png().unwrap();
        let len = png.len();
        for (owner, wid) in [(10, 12), (11, 13)] {
            let mut b = deliver(&clipboard, &target);
            assert_eq!(b.paste_png_len(owner, wid), None);
            assert_eq!(b.paste_png_len(11, 12), None);
            let mut b = deliver(&clipboard, &target);
            assert_eq!(b.paste_png_len(11, 12), Some(len));
            assert_eq!(b.take_paste_png(owner, wid, len), Err(Unavailable));
        }
        for size in [0, len - 1, len + 1, usize::MAX] {
            let mut b = deliver(&clipboard, &target);
            assert_eq!(b.paste_png_len(11, 12), Some(len));
            assert_eq!(b.take_paste_png(11, 12, size), Err(TooLarge));
            assert_eq!(b.take_paste_png(11, 12, len), Err(Unavailable));
        }
        let mut b = deliver(&clipboard, &target);
        assert_eq!(b.take_paste_png(11, 12, len), Err(Unavailable));
        assert_eq!(b.paste_png_len(11, 12), None);
        let mut b = deliver(&clipboard, &target);
        assert_eq!(b.paste_png_len(11, 12), Some(len));
        assert_eq!(b.paste_png_len(11, 12), None);
        assert_eq!(b.take_paste_png(11, 12, len), Err(Unavailable));
        let mut b = deliver(&clipboard, &target);
        assert_eq!(b.paste_png_len(11, 12), Some(len));
        assert_eq!(b.take_paste_png(11, 12, len).unwrap().as_slice(), png);
        assert_eq!(b.take_paste_png(11, 12, len), Err(Unavailable));
        assert_eq!(
            deliver(&clipboard, &target).take_paste(512),
            Err(Unavailable)
        );
    }

    #[test]
    fn queued_image_is_revoked_by_focus_loss_replacement_text_timeout_and_close() {
        let mut clipboard = Clipboard::default();
        for action in 0..7 {
            sample(&mut clipboard, 0x112233);
            let key = clipboard.capture_key().unwrap();
            let target = Arc::new(PaintTarget {
                owner: 11,
                window: 12,
            });
            let mut b = deliver(&clipboard, &target);
            let n = b.paste_png_len(11, 12).unwrap();
            match action {
                0 => drop(target),
                1 => clipboard.clear_png(),
                2 => sample(&mut clipboard, 0x445566),
                3 => {
                    clipboard.set_text("later").unwrap();
                    assert!(clipboard.png_for(key).is_some());
                    assert_eq!(deliver(&clipboard, &target).paste_png_len(11, 12), None);
                }
                4 => b.wait(1, 0),
                5 => b.poll(false, || None),
                _ => {
                    b.poll(true, || Some(keyboard_word()));
                    b.take(2).unwrap();
                }
            }
            assert_eq!(b.take_paste_png(11, 12, n), Err(Unavailable));
        }
        fn keyboard_word() -> u64 {
            CanvasInput::Key {
                key: CanvasKey::Letter('v'),
                ctrl: true,
                shift: true,
            }
            .encode()
            .unwrap()
        }
    }

    #[test]
    fn plain_v_and_other_canvases_keep_the_existing_text_only_protocol() {
        let target = Arc::new(PaintTarget {
            owner: 11,
            window: 12,
        });
        let mut clipboard = Clipboard::default();
        clipboard.set_text("note").unwrap();
        sample(&mut clipboard, 0x112233);
        for shift in [false, true] {
            let input = CanvasInput::Key {
                key: CanvasKey::Letter('v'),
                ctrl: true,
                shift,
            };
            let mut b = Mailbox::default();
            b.poll_client(None, || WindowEvent::keyboard(input, clipboard.text()));
            b.take(1).unwrap();
            assert_eq!(b.take_paste(4).as_deref(), Ok("note"));
            if !shift {
                b.poll_client(None, || {
                    WindowEvent::paint_keyboard(input, &clipboard, &target)
                });
                b.take(2).unwrap();
                assert_eq!(b.take_paste(4).as_deref(), Ok("note"));
            }
        }
    }
}
