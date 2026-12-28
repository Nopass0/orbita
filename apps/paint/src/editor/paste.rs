//! A paste is a single undoable edit above the selected layer.
use super::{Editor, Redraw};
use crate::{document::MAX_LAYERS, storage};

impl Editor {
    pub(super) fn paste_capture(
        &mut self,
        en: bool,
        read: impl FnOnce() -> Result<Vec<u8>, i64>,
    ) -> Redraw {
        if !self.idle() {
            return Redraw::None;
        }
        let doc = &mut self.history.doc;
        let msg = if doc.layers.len() >= MAX_LAYERS {
            ("Нужно меньше 6 слоёв", "Six layers already")
        } else if let Ok(png) = read() {
            if let Some(layer) = storage::decode_capture(&png) {
                let before = doc.clone();
                let target = doc.current + 1;
                doc.layers.insert(target, layer);
                doc.current = target;
                self.history.record(before);
                self.status = if en {
                    "Pasted as a layer"
                } else {
                    "Снимок на слое"
                }
                .into();
                return Redraw::Full;
            }
            ("Неверный снимок", "Invalid screenshot")
        } else {
            ("Нет нового снимка", "No new screenshot")
        };
        self.status = if en { msg.1 } else { msg.0 }.into();
        Redraw::Controls
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Document, Edit, HEIGHT, WIDTH};

    fn rgb(w: usize, h: usize) -> Vec<u8> {
        let pixels: Vec<u8> = (0..h)
            .flat_map(|y| (0..w).flat_map(move |x| [x as u8, y as u8, 40]))
            .collect();
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, w as u32, h as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&pixels).unwrap();
        writer.finish().unwrap();
        out
    }

    #[test]
    fn paste_above_hidden_selection_is_centered_undoable_and_does_not_replace_layers() {
        let mut editor = Editor::new(Document::default());
        assert!(editor.history.edit(Edit::New));
        assert!(editor.history.edit(Edit::Lower));
        assert!(editor.history.edit(Edit::Toggle));
        let original = editor.history.doc.clone();
        assert_eq!(editor.paste_capture(false, || Ok(rgb(4, 2))), Redraw::Full);
        let pasted = editor.history.doc.clone();
        assert_eq!(pasted.current, 1);
        assert_eq!(pasted.layers.len(), 3);
        assert_eq!(pasted.layers[0], original.layers[0]);
        assert_eq!(pasted.layers[2], original.layers[1]);
        assert_eq!(pasted.selected().get(0, 0), 0);
        assert_eq!(
            pasted.selected().get(WIDTH / 2, HEIGHT / 2).to_le_bytes(),
            [2, 1, 40, 255]
        );
        assert!(editor.history.back(false));
        assert_eq!(editor.history.doc, original);
        assert!(editor.history.back(true));
        assert_eq!(editor.history.doc, pasted);
    }

    #[test]
    fn decoding_is_atomic_and_does_not_destroy_redo() {
        let mut editor = Editor::new(Document::default());
        let file = rgb(4, 5);
        assert_eq!(
            editor.paste_capture(true, || Ok(file.clone())),
            Redraw::Full
        );
        assert!(editor.history.back(false));
        let before = editor.history.doc.clone();
        for bytes in [
            Err(-1),
            Ok(vec![]),
            Ok(file[..file.len() - 9].to_vec()),
            Ok(storage::png(&before).unwrap()),
            Ok(b"ORBPAINT".to_vec()),
        ] {
            assert_eq!(editor.paste_capture(true, || bytes), Redraw::Controls);
            assert_eq!(editor.history.doc, before);
        }
        assert!(editor.history.back(true));
        for _ in 2..MAX_LAYERS {
            assert!(editor.history.edit(Edit::New));
        }
        assert_eq!(editor.paste_capture(true, || panic!()), Redraw::Controls);
        assert_eq!(editor.history.doc.layers.len(), MAX_LAYERS);
    }

    #[test]
    fn wide_and_tall_captures_fit_the_canvas_without_a_second_full_buffer() {
        for (w, h, x, y, first) in [
            (1920, 1080, 0, 28, [1, 1, 40, 255]),
            (1, 832, WIDTH / 2 - 1, 0, [0, 1, 40, 255]),
            (1280, 1, 0, HEIGHT / 2 - 1, [1, 0, 40, 255]),
        ] {
            let layer = storage::decode_capture(&rgb(w, h)).unwrap();
            assert_eq!(layer.get(x, y).to_le_bytes(), first);
            if x > 0 {
                assert_eq!(layer.get(x - 1, y), 0);
            }
            if y > 0 {
                assert_eq!(layer.get(x, y - 1), 0);
            }
        }
    }
}
