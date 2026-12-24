//! A bounded single-line editor for user input sent to a guest program.
use super::*;

pub(super) struct Filter<'a> {
    max_bytes: usize,
    accepts: &'a dyn Fn(&str) -> bool,
    rejected: bool,
}

impl Filter<'_> {
    /// Preserve the text and character-based selection on rejection. Avoid
    /// copying or measuring a large clipboard value before the size check.
    pub(super) fn apply(&mut self, edit: &mut TextEdit, input: &FrameInput, clip: &mut Clipboard) {
        if input.text.is_empty() && input.keys.is_empty() {
            return;
        }
        let mut bytes = input.text.len();
        for key in &input.keys {
            if key.down && key.mods.ctrl && key.key == Key::Char('v') {
                bytes = bytes.saturating_add(clip.text().len());
            }
        }
        if bytes > self.max_bytes {
            self.rejected = true;
            return;
        }
        let before = edit.clone();
        if edit.apply(input, clip)
            && (edit.text.len() > self.max_bytes || !(self.accepts)(&edit.text))
        {
            *edit = before;
            self.rejected = true;
        }
    }
}

impl Ui {
    /// Apply a whole edit before drawing. The boolean signals rejection,
    /// so the surrounding form can explain the constraint to its user.
    pub(crate) fn filtered_field(
        &mut self,
        id: Id,
        r: Rect,
        edit: &mut TextEdit,
        placeholder: &str,
        icon: Option<Icon>,
        max_bytes: usize,
        accepts: &dyn Fn(&str) -> bool,
    ) -> (Resp, bool) {
        let mut filter = Filter {
            max_bytes,
            accepts,
            rejected: false,
        };
        let response = self.field_content(id, r, edit, placeholder, icon, true, Some(&mut filter), None);
        (response, filter.rejected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{KeyEvent, Modifiers};

    #[test]
    fn android_filtered_field_rejects_whole_edits_before_rendering() {
        let mut edit = TextEdit::new("два");
        edit.anchor = 0;
        let original = edit.clone();
        let mut clip = Clipboard::default();
        let mut paste = FrameInput::default();
        paste.keys.push(KeyEvent {
            key: Key::Char('v'),
            down: true,
            mods: Modifiers {
                ctrl: true,
                ..Default::default()
            },
        });
        let mut filter = Filter {
            max_bytes: 8,
            accepts: &|value| value.encode_utf16().count() <= 3,
            rejected: false,
        };
        for value in ["🌍🌍", "123456789", "1234"] {
            clip.set_text(value).unwrap();
            filter.rejected = false;
            filter.apply(&mut edit, &paste, &mut clip);
            assert!(filter.rejected);
            assert_eq!(edit, original);
            assert_eq!(clip.text(), value);
        }
        clip.set_text("🌍!").unwrap();
        filter.rejected = false;
        filter.apply(&mut edit, &paste, &mut clip);
        assert!(!filter.rejected);
        assert_eq!(edit.text, "🌍!");
        assert_eq!(edit.cursor, 2);
    }
}
