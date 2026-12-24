use super::*;

fn admissible_number(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b' ' | b'+' | b'-' | b'(' | b')'))
}

impl People {
    pub(super) fn edit(&mut self, cx: &mut AppCx) {
        self.name = TextEdit::new(self.selected_person().map_or("", |p| p.name.as_str()));
        self.number = TextEdit::new(self.selected.as_ref().map_or("", Number::as_str));
        self.navigate(cx, Screen::Form);
    }

    fn save(&mut self, cx: &mut AppCx, number: Number) {
        let mut person = self
            .selected_person()
            .cloned()
            .unwrap_or_else(|| Person::new(number));
        person.name = self.name.text.trim().into();
        person.number = number;
        if !person.named() {
            return;
        }
        if self.commit(cx, Some(person)) {
            self.navigate(cx, Screen::Card);
            self.note(
                cx,
                cx.settings
                    .language
                    .text("Контакт сохранён", "Contact saved"),
            );
        }
    }

    pub(super) fn form(&mut self, cx: &mut AppCx, area: Rect) {
        let l = cx.settings.language;
        let d = cx.ui.views.phone;
        let t = cx.ui.theme;
        let (bar, body) = area.split_top(60f32.min(area.h * 0.145));
        let title = if self.selected_person().is_some_and(Person::named) {
            l.text("Изменить контакт", "Edit contact")
        } else {
            l.text("Новый контакт", "New contact")
        };
        if header(cx, bar, title) {
            self.back(cx);
            return;
        }
        let (badge, body) = body.split_top((body.h - 301.).clamp(0., 171.));
        let size = d.avatar.min(badge.h * 0.78);
        if size >= 39. {
            let disk = badge.center_box(size, size);
            cx.ui.p.rect(
                disk,
                size * 0.5,
                Paint::Solid(d.key.color(t).mix(t.accent_text, 0.12)),
            );
            if self.name.text.trim().is_empty() {
                cx.ui.icon(
                    Icon::IUser,
                    disk.center_box(size * 0.5, size * 0.5),
                    t.accent_text,
                );
            } else {
                initials(cx.ui, disk, &self.name.text, t.ink);
            }
        }
        let height = (body.h * 0.31).min(91.);
        let (person, rest) = body.split_top(height);
        let (number, rest) = rest.split_top(height);
        let line = height.min(78.) * 0.345;
        let (label, person) = person.split_top(line);
        fit(
            cx.ui,
            label,
            text::TITLE_SM,
            l.text("Имя", "Name"),
            t.ink_muted,
            0.,
        );
        let (label, number) = number.split_top(line);
        fit(
            cx.ui,
            label,
            text::TITLE_SM,
            l.text("Телефон", "Phone"),
            t.ink_muted,
            0.,
        );
        let name_id = cx.id("contact-field-name");
        let number_id = cx.id("contact-field-number");
        let (name, failed_name) = cx.ui.filtered_field(
            name_id,
            person.inset_xy(0., 4.),
            &mut self.name,
            l.text("Введите имя", "Enter name"),
            Some(Icon::IUser),
            NAME_BYTES,
            &acceptable,
        );
        let (tel, failed_number) = cx.ui.filtered_field(
            number_id,
            number.inset_xy(0., 4.),
            &mut self.number,
            l.text("Номер телефона", "Phone number"),
            Some(Icon::IPhone),
            64,
            &admissible_number,
        );
        if name.clicked {
            cx.ui.focus = Some(number_id);
        }
        if cx.focused && cx.ui.input.pressed(Key::Tab) {
            cx.ui.focus = Some(if cx.ui.focus == Some(name_id) {
                number_id
            } else {
                name_id
            });
        }
        if failed_name {
            self.note(
                cx,
                l.text(
                    "До 64 символов без переносов",
                    "Up to 64 characters, one line",
                ),
            );
        }
        if failed_number {
            self.note(
                cx,
                l.text("Только цифры и префикс +", "Digits and optional leading +"),
            );
        }
        let valid = Number::parse(&self.number.text);
        let preview = if let Some(n) = valid {
            display_number(n.as_str())
        } else if self.number.text.is_empty() {
            l.text("Можно вставить номер", "You can paste a number")
                .into()
        } else {
            l.text("Введите до 20 цифр", "Enter up to 20 digits").into()
        };
        let (hint_area, rest) = rest.split_top(47f32.min(rest.h * 0.38));
        hint(cx, hint_area, self.message, &preview);
        let bar = rest.split_top(59f32.min(rest.h)).0;
        let enabled = valid.is_some() && !self.name.text.trim().is_empty();
        let mut submit = tel.clicked;
        for (index, item) in d.edit.iter().enumerate() {
            let tile = Rect::new(bar.x + bar.w * index as f32 / 2., bar.y, bar.w * 0.5, bar.h);
            if item == 0 {
                if button(
                    cx,
                    "contact-cancel",
                    tile,
                    l.text("Отмена", "Cancel"),
                    t.ink,
                    true,
                ) {
                    self.back(cx);
                    return;
                }
            } else if button(
                cx,
                "contact-save",
                tile,
                l.text("Сохранить", "Save"),
                t.accent_text,
                enabled,
            ) {
                submit = true;
            }
        }
        if submit
            && enabled
            && let Some(n) = valid
        {
            self.save(cx, n);
        }
    }
}
