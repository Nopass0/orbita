use super::flow::{Editing, Flow, Pen};
use super::*;
use orbita_office::document::Role;

impl View {
    pub(super) fn paper(&mut self, r: Rect, page: &mut Page) {
        let File::Text(doc) = &page.state.file else {
            return;
        };
        let card = Rect::new(r.x + 69, r.y + 17, r.w - 138, r.h - 17);
        let text = Rect::new(card.x + 54, card.y + 34, card.w - 108, card.h - 49);
        let accent = self.tone("blue");
        let muted = self.tone("muted");
        self.fill(card, 10, self.tone("edge"));
        self.fill(card.inset(1), 9, self.tone("surface"));
        // Crop marks indicate the left and right text margins. They are
        // ignored in saved documents and when computing a selection.
        for x in [text.x, text.right()] {
            self.fill(Rect::new(x, text.y - 14, 1, 7), 0, self.tone("edge"));
            self.fill(
                Rect::new(if x == text.x { x - 6 } else { x }, text.y - 8, 7, 1),
                0,
                self.tone("edge"),
            );
        }
        let mut layout = Flow::new(text.w, 0);
        let mut len = 0;
        for (index, p) in doc.paragraphs.iter().enumerate() {
            if index > 0 {
                layout.next_paragraph();
                len += 1;
            }
            let (default_size, default_color) = match p.role {
                Role::Body => (20, self.scene.root().color),
                Role::Title => (36, self.scene.root().color),
                Role::Heading => (27, accent),
                Role::Quote => (21, muted),
            };
            for run in &p.runs {
                let f = run.face;
                let pen = Pen {
                    size: f
                        .size
                        .map(|s| (s.saturating_mul(5) / 6).clamp(12, 65))
                        .unwrap_or(default_size),
                    color: f.color.map(rgb).unwrap_or(default_color),
                    bold: f.bold || matches!(p.role, Role::Title | Role::Heading),
                    italic: f.italic || p.role == Role::Quote,
                    underline: f.underline,
                };
                layout.push(self, &run.text, pen);
                len += run.text.chars().count();
            }
            layout.finish(p.align, p.role == Role::Quote, default_size, 5);
        }
        if len == 0 {
            self.label(
                Rect::new(text.x + 8, text.y, text.w - 16, 31),
                self.lang("Начните печатать…", "Start typing…"),
                20,
                muted,
                false,
                false,
            );
        }
        let pos = page.state.pos;
        let first = layout.first(page.first_line, pos.head, text.h);
        page.first_line = first;
        let initial = self.hits.len();
        self.hits.push((card, Hit::Text(len)));
        let editor = Editing {
            pos,
            caret: accent,
            selection: self.tone("highlight"),
        };
        let last = layout.draw(self, text, first, Some(editor));
        let n = layout.len();
        if first > 0 || last < n {
            let outer = Rect::new(card.right() + 12, card.y + 10, 5, card.h - 22);
            self.fill(outer, 2, self.tone("edge"));
            let height = (usize::from(outer.h) * (last - first) / n).max(16) as u16;
            let y = usize::from(outer.h - height) * first / (n - (last - first));
            self.fill(
                Rect::new(outer.x, outer.y + y as u16, outer.w, height),
                2,
                muted,
            );
        }
        // Clicks in the bottom margin go to the last visible character.
        self.hits[initial].1 = self.hits.last().unwrap().1;
    }
}
