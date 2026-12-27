use super::flow::{Editing, Flow, Pen};
use super::*;
use orbita_office::document::Align;
use orbita_office::slides::Slide;

fn widescreen(space: Rect) -> Rect {
    let width = space.w.min(space.h * 16 / 9);
    let height = width * 9 / 16;
    Rect::new(
        space.x + (space.w - width) / 2,
        space.y + (space.h - height) / 2,
        width,
        height,
    )
}

fn fade(a: Color, b: Color) -> Color {
    std::array::from_fn(|i| ((u16::from(a[i]) * 2 + u16::from(b[i])) / 3) as u8)
}

impl View {
    fn thumb(&mut self, box_: Rect, index: usize, slide: &Slide, selected: bool) {
        let [bg, title, body, divider] = slide.theme.colors().map(rgb);
        self.hits.push((box_, Hit::Item(index)));
        let accent = self.tone(if selected { "plum" } else { "muted" });
        self.label(
            Rect::new(box_.x, box_.y, 31, 30),
            &(index + 1).to_string(),
            16,
            accent,
            selected,
            true,
        );
        let rim = Rect::new(box_.x + 32, box_.y, box_.w - 32, box_.h);
        if selected {
            self.fill(rim, 9, accent);
        }
        let card = rim.inset(4);
        self.fill(card, 6, bg);
        let x = card.x + 12;
        self.fill(Rect::new(x, card.y + 9, 17, 2), 1, divider);
        self.label(
            Rect::new(x, card.y + 13, card.w - 21, 18),
            &slide.title,
            13,
            title,
            true,
            false,
        );
        for (i, line) in slide.body.lines().take(3).enumerate() {
            self.label(
                Rect::new(x, card.y + 32 + (i as u16) * 13, card.w - 21, 13),
                line,
                10,
                body,
                false,
                false,
            );
        }
    }

    pub(super) fn deck(&mut self, r: Rect, page: &mut Page) {
        let File::Slides(deck) = &page.state.file else {
            return;
        };
        let index = page.state.index;
        let slide = &deck.slides[index];
        let count = deck.slides.len();
        let show = page.show;
        let space = if show {
            self.fill(r, 0, rgb(0x101521));
            self.hits.push((r, Hit::Show));
            r
        } else {
            self.fill(Rect::new(r.x, r.y, 203, r.h), 0, self.tone("surface"));
            self.fill(Rect::new(r.x + 202, r.y, 1, r.h), 0, self.tone("edge"));
            let n = usize::from((r.h - 16) / 101);
            let first = index.saturating_sub(n - 1);
            for (i, s) in deck.slides.iter().enumerate().skip(first).take(n) {
                let box_ = Rect::new(r.x + 2, r.y + 13 + ((i - first) * 101) as u16, 187, 94);
                self.thumb(box_, i, s, i == index);
            }
            Rect::new(r.x + 223, r.y + 20, r.w - 243, r.h - 40)
        };
        let card = widescreen(space);
        let [bg, title, body, divider] = slide.theme.colors().map(rgb);
        self.fill(card, if show { 0 } else { 9 }, bg);
        let margin = card.w * 8 / 100;
        let left = card.x + margin;
        self.fill(
            Rect::new(
                left,
                card.y + card.h * 11 / 100,
                card.w * 9 / 100,
                card.h / 96 + 1,
            ),
            2,
            divider,
        );
        let split = slide.title.chars().count() + 1;
        let pos = page.state.pos;
        for (is_title, content, offset, ink, placeholder) in [
            (
                true,
                slide.title.as_str(),
                0,
                title,
                self.lang("Заголовок", "Slide title"),
            ),
            (
                false,
                slide.body.as_str(),
                split,
                body,
                self.lang("Текст слайда", "Slide text"),
            ),
        ] {
            let (top, height, size) = if is_title {
                (16, 27, card.w / 17)
            } else {
                (44, 49, card.w / 30)
            };
            let area = Rect::new(
                left,
                card.y + card.h * top / 100,
                card.w - 2 * margin,
                card.h * height / 100,
            );
            let mut size = size.max(16);
            let mut layout;
            loop {
                layout = Flow::new(area.w, offset);
                let pen = Pen {
                    size,
                    color: ink,
                    bold: is_title,
                    italic: false,
                    underline: false,
                };
                layout.push(self, content, pen);
                layout.finish(Align::Left, false, size, 0);
                if size <= 15
                    || layout.len() * (usize::from(size) + usize::from(size) / 3)
                        <= usize::from(area.h)
                {
                    break;
                }
                size = (size * 4 / 5).max(15);
            }
            let active = (pos.head < split) == is_title;
            let edit = (!show).then_some(Editing {
                pos,
                caret: divider,
                selection: fade(bg, ink),
            });
            if !show {
                self.hits
                    .push((area, Hit::Text(offset + content.chars().count())));
                if content.is_empty() {
                    let hint = Rect::new(left + 5, area.y, area.w - 5, size + size / 3);
                    self.label(hint, placeholder, size, fade(ink, bg), is_title, false);
                }
            }
            let first = if active && !show {
                layout.first(0, pos.head, area.h)
            } else {
                0
            };
            let last = layout.draw(self, area, first, edit);
            if !show && (first != 0 || last < layout.len()) {
                self.label(
                    Rect::new(area.right(), area.y, margin, area.h),
                    "…",
                    20,
                    ink,
                    true,
                    true,
                );
            }
        }
        if show {
            let exit = Rect::new(r.right() - 105, r.y + 6, 96, 26);
            self.hits.push((exit, Hit::Exit));
            self.fill(exit, 8, rgb(0x243249));
            self.label(
                exit,
                &format!("{} / {}   Esc", index + 1, count),
                15,
                rgb(0xf5faff),
                false,
                true,
            );
        }
    }
}
