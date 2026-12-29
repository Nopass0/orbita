//! A single-column TextView can flow over multiple lines. Preserve exact
//! byte ranges so measurement, drawing and touch targets always agree.
use super::*;
use crate::gfx::text::Fonts;

const MAX_LINES: usize = 16;
const MAX_BYTES: usize = 2048;

struct Entry {
    text: String,
    style: TextStyle,
    width: f32,
    spans: Vec<(usize, usize)>,
    visible: bool,
    // The last displayed paragraph may fit exactly while further paragraphs
    // are omitted. Keep an explicit ellipsis for that case.
    tail: String,
}

#[derive(Default)]
pub(super) struct Cache {
    entries: Vec<Option<Entry>>,
    advances: Vec<f32>,
    #[cfg(test)]
    measurements: usize,
}

impl Cache {
    pub(super) fn prepare(&mut self, fonts: &mut Fonts, app: &Activity, width: f32) {
        for entry in self.entries.iter_mut().flatten() {
            entry.visible = false;
        }
        for row in app.rows() {
            let [view] = row else { continue };
            if view.kind != Widget::Text || view.ems() > 0 || view.text.len() > MAX_BYTES {
                continue;
            }
            let [left, _, right, _] = view.frame_insets();
            let available =
                (width - f32::from(view.padding[0] + view.padding[2] + left + right) - 10.).max(1.);
            self.measure(fonts, view, available);
        }
        // Don't pin stale application text after a layout change.
        for slot in &mut self.entries {
            if slot.as_ref().is_some_and(|e| !e.visible) {
                *slot = None;
            }
        }
    }

    fn measure(&mut self, fonts: &mut Fonts, view: &View, width: f32) {
        let style = label_style(view);
        let key = view.identity();
        if self.entries.len() <= key {
            self.entries.resize_with(key + 1, || None);
        }
        let slot = &mut self.entries[key];
        if let Some(entry) = slot
            && entry.width == width
            && entry.style == style
            && entry.text == view.text
        {
            entry.visible = true;
            return;
        }
        #[cfg(test)]
        {
            self.measurements += 1;
        }
        let entry = slot.get_or_insert_with(|| Entry {
            text: String::new(),
            width,
            style,
            spans: Vec::new(),
            tail: String::new(),
            visible: true,
        });
        entry.visible = true;
        entry.width = width;
        entry.style = style;
        entry.text.clone_from(&view.text);
        entry.flow(fonts, &mut self.advances);
    }

    pub(super) fn lines(&self, view: &View) -> Option<impl Iterator<Item = &str>> {
        let entry = self.entries.get(view.identity())?.as_ref()?;
        Some(entry.spans.iter().enumerate().map(move |(i, &(a, b))| {
            if i + 1 == MAX_LINES && !entry.tail.is_empty() {
                entry.tail.as_str()
            } else {
                &entry.text[a..b]
            }
        }))
    }

    pub(super) fn spans(&self, view: &View) -> Option<&[(usize, usize)]> {
        self.entries
            .get(view.identity())?
            .as_ref()
            .map(|e| e.spans.as_slice())
    }
}

impl Entry {
    fn flow(&mut self, fonts: &mut Fonts, advances: &mut Vec<f32>) {
        self.spans.clear();
        self.tail.clear();
        let mut base = 0;
        for paragraph in self.text.split('\n') {
            if self.spans.len() >= MAX_LINES {
                let (a, b) = self.spans[MAX_LINES - 1];
                self.tail.push_str(&self.text[a..b]);
                self.tail.push('…');
                break;
            }
            advances.clear();
            fonts.append_caret_positions(&self.style, paragraph, advances);
            let (mut from, mut index) = (0, 0);
            let mut origin = 0.;
            let mut space = None;
            for (i, (byte, ch)) in paragraph.char_indices().enumerate() {
                if i == index {
                    // Even a narrow box accepts one glyph.
                    continue;
                }
                if ch == ' ' {
                    space = Some((byte, byte + 1, i + 1));
                }
                if advances[i + 1] - origin - self.style.tracking <= self.width {
                    continue;
                }
                if self.spans.len() + 1 == MAX_LINES {
                    // Keep the rest of this line together for native ellipsis.
                    break;
                }
                let (end, next, at) = space.take().unwrap_or((byte, byte, i));
                self.spans.push((base + from, base + end));
                from = next;
                index = at;
                // Remove the kerning pair across the new line boundary. This
                // matters when an unbroken URL is split between two letters.
                if let Some(first) = paragraph[from..].chars().next() {
                    let width =
                        fonts.measure(&self.style, &paragraph[from..from + first.len_utf8()], 1.);
                    origin = advances[index + 1] - width - self.style.tracking;
                }
            }
            if from < paragraph.len() || paragraph.is_empty() {
                self.spans.push((base + from, base + paragraph.len()));
            }
            base += paragraph.len() + 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Activity {
        let bytes = include_bytes!("../../../../../../orbita-apk/tests/relay/Relay.apk");
        Package::inspect(bytes.to_vec()).unwrap().launch().unwrap()
    }

    #[test]
    fn android_paragraph_cache_reuses_exact_width_style_and_text() {
        let mut fonts = Fonts::new();
        let mut cache = Cache::default();
        let app = sample();
        let mut view = app.views()[0].clone();
        cache.prepare(&mut fonts, &app, 232.);
        cache.prepare(&mut fonts, &app, 232.);
        assert_eq!(cache.measurements, 1);
        assert_eq!(cache.spans(&view).unwrap().len(), 1);
        cache.prepare(&mut fonts, &app, 84.);
        assert_eq!(cache.measurements, 2);
        assert!(cache.spans(&view).unwrap().len() >= 2);
        view.text = "Один два\n\nТри 🌊".into();
        cache.measure(&mut fonts, &view, 74.);
        let parts = cache
            .spans(&view)
            .unwrap()
            .iter()
            .map(|&(a, b)| &view.text[a..b])
            .collect::<Vec<_>>();
        assert_eq!(parts, ["Один два", "", "Три 🌊"]);
        view.text_sp = Some(24.);
        cache.measure(&mut fonts, &view, 74.);
        assert_eq!(cache.measurements, 4);
        assert!(cache.spans(&view).unwrap().len() > 3);
    }

    #[test]
    fn android_paragraphs_do_not_discard_instructions_or_hide_truncation() {
        let mut fonts = Fonts::new();
        let mut cache = Cache::default();
        let mut view = sample().views()[0].clone();
        view.text = "To open an image, select its address in the editor and send the selected text to this application.".into();
        cache.measure(&mut fonts, &view, 394.);
        let parts = cache.lines(&view).unwrap().collect::<Vec<_>>();
        assert!(parts.len() > 1);
        assert_eq!(parts.join(" "), view.text);
        let style = label_style(&view);
        view.text = "VAVToToWAVE".repeat(6);
        for width in [56., 90., 180., 394.] {
            cache.measure(&mut fonts, &view, width);
            for line in cache.lines(&view).unwrap().take(MAX_LINES - 1) {
                assert!(fonts.measure(&style, line, 1.) <= width + 0.01);
            }
        }
        view.text = "A\n".repeat(MAX_LINES);
        cache.measure(&mut fonts, &view, 170.);
        assert_eq!(cache.lines(&view).unwrap().last(), Some("A…"));
        view.text = "A".into();
        cache.measure(&mut fonts, &view, 170.);
        assert_eq!(cache.lines(&view).unwrap().last(), Some("A"));
    }

    #[test]
    fn android_paragraphs_keep_valid_utf8_under_narrow_and_large_windows() {
        let mut fonts = Fonts::new();
        let mut cache = Cache::default();
        let mut view = sample().views()[0].clone();
        view.text = "Север🌊Юг".repeat(20);
        cache.measure(&mut fonts, &view, 1.);
        let parts = cache.spans(&view).unwrap();
        assert_eq!(parts.len(), MAX_LINES);
        assert_eq!(
            parts
                .iter()
                .map(|&(a, b)| &view.text[a..b])
                .collect::<String>(),
            view.text
        );
        cache.measure(&mut fonts, &view, 4096.);
        assert_eq!(cache.spans(&view).unwrap(), [(0, view.text.len())]);
    }
}
