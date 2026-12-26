//! Common controls. The full painted row is also its hit area.
use super::*;

impl Canvas<'_> {
    pub(super) fn heading(&mut self, title: &str, subtitle: &str) {
        self.label(self.rect(36., 45.), title, TITLE, self.c.text);
        self.label(self.rect(80., 28.), subtitle, BODY, self.c.hint);
    }

    pub(super) fn choice(
        &mut self,
        item: Item,
        y: f32,
        icon: Icon,
        title: &str,
        note: &str,
        selected: bool,
    ) {
        let r = self.tile(item, self.rect(y, 88.), selected, 20.);
        let circle = Rect::new(r.x + 18., r.center().y - 23., 46., 46.);
        let ink = if selected { WHITE } else { self.c.accent };
        self.fill(
            circle,
            15.,
            if selected {
                self.c.button
            } else {
                self.c.accent.with_alpha(0.12)
            },
        );
        self.icon(circle, icon, ink, 25.);
        self.label(
            Rect::new(circle.right() + 16., r.y + 18., r.w - 122., 26.),
            title,
            SMALL_TITLE,
            self.c.text,
        );
        self.label(
            Rect::new(circle.right() + 16., r.y + 46., r.w - 120., 22.),
            note,
            DETAIL,
            self.c.hint,
        );
        let arrow = if selected && self.w.page == Page::Network {
            Icon::ICheck
        } else {
            Icon::IChevR
        };
        self.icon(
            Rect::new(r.right() - 43., r.y, 35., r.h),
            arrow,
            self.c.accent,
            19.,
        );
    }
    pub(super) fn row(&mut self, item: Item, y: f32, icon: Icon, title: &str, value: &str) {
        let r = self.tile(item, self.rect(y, 60.), false, 16.);
        let tile = Rect::new(r.x + 12., r.y, 33., r.h);
        self.icon(tile, icon, self.c.accent, 21.);
        self.label(
            Rect::new(tile.right() + 6., r.y, 153., r.h),
            title,
            BODY,
            self.c.text,
        );
        self.p.text_in(
            Rect::new(r.x + 205., r.y, r.w - 250., r.h),
            &DETAIL,
            value,
            self.c.hint,
            1.,
        );
        self.icon(
            Rect::new(r.right() - 38., r.y, 27., r.h),
            Icon::IChevR,
            self.c.hint,
            16.,
        );
    }

    pub(super) fn button(&mut self, item: Item, r: Rect, title: &str, primary: bool) {
        let active = self.active(item);
        let b = if primary {
            self.target(item, r);
            let b = r.inset(if self.down == Some(item) { 1.8 } else { 0. });
            let shade = self.c.button.mix(SKY, 0.36);
            self.p
                .rect(b, 15., Paint::linear(125., self.c.button, shade));
            if active {
                self.p
                    .stroke_rect(b.inset(-3.), 18., 1.6, self.c.accent.with_alpha(0.68));
            }
            b
        } else {
            self.tile(item, r, false, 15.)
        };
        self.centered(
            b,
            title,
            text::TITLE_SM,
            if primary { WHITE } else { self.c.text },
        );
    }
    pub(super) fn footer(&mut self, title: &str) {
        let r = self.rect(PANEL_HEIGHT - 81., 46.);
        self.button(
            Item::Back,
            Rect::new(r.x, r.y, 108., r.h),
            self.tr("Назад", "Back"),
            false,
        );
        if self.w.page != Page::Zone {
            let width = if self.w.page == Page::Confirm {
                238.
            } else {
                188.
            };
            self.button(
                Item::Next,
                Rect::new(r.right() - width, r.y, width, r.h),
                title,
                true,
            );
        }
    }

    pub(super) fn chip(&mut self, item: Item, r: Rect, icon: Icon) {
        let b = self.tile(item, r, false, 13.);
        self.icon(b, icon, self.c.accent, 20.);
    }
    pub(super) fn field(&mut self, item: Item, r: Rect, name: &str, value: &str, hidden: bool) {
        let ink = self.c.text;
        let b = self.tile(item, r, false, 15.);
        let (title, body) = if name.is_empty() {
            (Rect::new(0., 0., 0., 0.), b.inset_xy(17., 0.))
        } else {
            (
                Rect::new(b.x + 14., b.y, 146., b.h),
                Rect::new(b.x + 161., b.y, b.w - 181., b.h),
            )
        };
        if !name.is_empty() {
            self.label(title, name, DETAIL, self.c.hint)
        }
        let style = if item == Item::Digits {
            font(23., Face::Mono700)
        } else {
            BODY
        };
        let value = if hidden {
            let length = self.w.masked_len(item == Item::Repeat);
            "•".repeat(length.min(23))
        } else {
            String::from(value)
        };
        let mut shown = value.as_str();
        self.p.push_clip(body, 0.);
        while !shown.is_empty() && self.p.measure(&style, shown) > body.w - 6. {
            let mut chars = shown.chars();
            chars.next();
            shown = chars.as_str();
        }
        let len = self.p.text_in(body, &style, shown, ink, 0.);
        if self.w.focus == item {
            self.fill(
                Rect::new(body.x + len + 1., body.center().y - 10., 1.7, 20.),
                0.8,
                self.c.accent,
            );
        }
        self.p.pop_clip();
    }

    pub(super) fn feedback(&mut self, default: &str) {
        let hint = match self.w.hint {
            None => default,
            Some(Hint::MissingDisk) => self.tr(
                "Сначала выберите отдельный пустой диск.",
                "Select an empty, dedicated disk first.",
            ),
            Some(Hint::Size) => self.tr(
                "Проверьте размер раздела в МиБ.",
                "Check the partition size in MiB.",
            ),
            Some(Hint::Name) => self.tr(
                "Укажите имя из букв и цифр, кроме root и system.",
                "Enter a valid name other than root and system.",
            ),
            Some(Hint::Secret) if self.w.pin => {
                self.tr("Введите от 6 до 12 цифр.", "Enter 6 to 12 digits.")
            }
            Some(Hint::Secret) => {
                self.tr("Нужно хотя бы 8 символов.", "Use at least 8 characters.")
            }
            Some(Hint::Mismatch) => self.tr(
                "Поля не совпали. Повторите ввод.",
                "The two entries do not match. Try again.",
            ),
            Some(Hint::TooLong) => self.tr(
                "Ввод слишком длинный. Очистите поле и повторите.",
                "Entry too long. Clear the field and try again.",
            ),
            Some(Hint::Code) => self.tr(
                "Цифры не совпали. Запись не началась.",
                "The digits do not match. No writes made.",
            ),
        };
        let color = if self.w.hint.is_some() {
            self.c.warn
        } else {
            self.c.hint
        };
        self.label(self.rect(400., 30.), hint, CAP, color);
    }
    pub(super) fn info(&mut self, y: f32, name: &str, value: &str) {
        let r = self.rect(y, 42.);
        let mark = Rect::new(r.x, r.y, 156., r.h);
        self.label(mark, name, DETAIL, self.c.hint);
        self.p.text_in(
            Rect::new(mark.right(), r.y, r.w - mark.w, r.h),
            &BODY,
            value,
            self.c.text,
            1.,
        );
        self.fill(
            Rect::new(r.x, r.bottom(), r.w, 1.),
            0.,
            self.c.hint.with_alpha(0.14),
        );
    }
    pub(super) fn select(&mut self, item: Item, y: f32, label: &str, note: &str, picked: bool) {
        let r = self.tile(item, self.rect(y, 51.), picked, 14.);
        let w = if note.is_empty() {
            r.w - 64.
        } else {
            r.w * 0.54
        };
        self.label(Rect::new(r.x + 15., r.y, w, r.h), label, BODY, self.c.text);
        self.p.text_in(
            Rect::new(r.x + 20. + w, r.y, r.w - w - 64., r.h),
            &CAP,
            note,
            self.c.hint,
            1.,
        );
        if picked {
            self.icon(
                Rect::new(r.right() - 38., r.y, 26., r.h),
                Icon::ICheck,
                self.c.accent,
                18.,
            )
        }
    }
    pub(super) fn scroll_hint(&mut self, length: usize, y: f32) {
        let h = Wizard::VISIBLE as f32 * 58. - 7.;
        if length > Wizard::VISIBLE {
            let bar = h * Wizard::VISIBLE as f32 / length as f32;
            let track = Rect::new(self.body.right() + 8., self.body.y + y, 4., h);
            self.fill(track, 2., self.c.hint.with_alpha(0.12));
            let offset =
                (h - bar.max(14.)) * self.w.offset as f32 / (length - Wizard::VISIBLE) as f32;
            self.fill(
                Rect::new(track.x, track.y + offset, 4., bar.max(14.)),
                2.,
                self.c.accent.with_alpha(0.75),
            )
        }
    }
}
