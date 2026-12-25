use super::*;

impl People {
    fn confirm(&mut self, cx: &mut AppCx, mut person: Person, choice: Confirm) {
        let l = cx.settings.language;
        let mut keep = true;
        let message = match choice {
            Confirm::Block => {
                person.blocked = true;
                l.text("Номер заблокирован", "Caller blocked")
            }
            Confirm::Unblock => {
                person.blocked = false;
                keep = person.named();
                l.text("Блокировка снята", "Caller unblocked")
            }
            Confirm::Remove => {
                // Removing identity data must not accidentally lift a rule.
                person.name.clear();
                person.favorite = false;
                keep = person.blocked;
                l.text("Контакт удалён", "Contact removed")
            }
        };
        if self.commit(cx, keep.then_some(person)) {
            if !keep {
                self.navigate(cx, Screen::List);
            }
            self.note(cx, message);
        }
    }

    fn moderation(&mut self, cx: &mut AppCx, area: Rect, person: &Person) {
        let l = cx.settings.language;
        let t = cx.ui.theme;
        let d = cx.ui.views.phone;
        let r = area.split_top(117f32.min(area.h)).0;
        let (first, second) = r.split_top(r.h * 0.5);
        if let Some(choice) = self.pending {
            let (label, confirm) = match choice {
                Confirm::Block => (
                    l.text(
                        "Отклонять входящие с этого номера?",
                        "Decline calls from this exact number?",
                    ),
                    l.text("Блокировать", "Block"),
                ),
                Confirm::Unblock => (
                    l.text(
                        "Разрешить входящие с этого номера?",
                        "Allow calls from this number?",
                    ),
                    l.text("Разблокировать", "Unblock"),
                ),
                Confirm::Remove if person.blocked => (
                    l.text(
                        "Удалить имя и оставить блокировку?",
                        "Remove the name and keep blocking?",
                    ),
                    l.text("Удалить", "Remove"),
                ),
                Confirm::Remove => (
                    l.text(
                        "Удалить контакт с этого устройства?",
                        "Remove contact from this device?",
                    ),
                    l.text("Удалить", "Remove"),
                ),
            };
            fit(cx.ui, first, text::TITLE_SM, label, t.ink, 0.5);
            let (cancel, apply) = second.split_left(second.w * 0.47);
            if button(
                cx,
                "rule-cancel",
                cancel,
                l.text("Отмена", "Cancel"),
                t.ink,
                true,
            ) {
                self.pending = None;
            }
            if button(
                cx,
                "rule-confirm",
                apply,
                confirm,
                if choice == Confirm::Unblock {
                    t.accent_text
                } else {
                    t.danger
                },
                true,
            ) {
                self.confirm(cx, person.clone(), choice);
            }
        } else {
            let mut places = [first, second].into_iter();
            for item in d.rules.iter() {
                if item == 1 && !person.named() {
                    continue;
                }
                let Some(line) = places.next() else {
                    break;
                };
                let (action, label, color) = if item == 1 {
                    (
                        Confirm::Remove,
                        l.text("Удалить контакт", "Remove contact"),
                        t.danger,
                    )
                } else if person.blocked {
                    (
                        Confirm::Unblock,
                        l.text("Снять блокировку", "Unblock caller"),
                        t.accent_text,
                    )
                } else {
                    (
                        Confirm::Block,
                        l.text("Блокировать входящие", "Block incoming calls"),
                        t.danger,
                    )
                };
                let key = if item == 1 {
                    "contact-delete"
                } else {
                    "contact-block"
                };
                if button(cx, key, line, label, color, true) {
                    self.pending = Some(action);
                }
            }
        }
    }

    pub(super) fn card(&mut self, cx: &mut AppCx, area: Rect) -> Option<Number> {
        let t = cx.ui.theme;
        let d = cx.ui.views.phone;
        let l = cx.settings.language;
        let number = self.selected?;
        let mut person = self
            .selected_person()
            .cloned()
            .unwrap_or_else(|| Person::new(number));
        let (title, body) = area.split_top(57f32.min(area.h * 0.121));
        let heading = if person.blocked {
            l.text("Заблокирован", "Blocked caller")
        } else if person.named() {
            l.text("Контакт", "Contact")
        } else {
            l.text("Номер", "Phone number")
        };
        if header(cx, title, heading) {
            self.back(cx);
            return None;
        }
        let (body, footer) = body.split_bottom(125f32.min(body.h * 0.33));
        let (hero, tools) = body.split_bottom(169f32.min(body.h * 0.60));
        let (photo, caption) = hero.split_bottom(85f32.min(hero.h * 0.59));
        let size = (photo.h * 0.78).min(d.avatar).min(photo.w * 0.48);
        if size >= 24. {
            avatar(cx.ui, photo.center_box(size, size), &person);
        }
        let formatted = display_number(number.as_str());
        if person.named() {
            let (name, number) = caption.split_top(caption.h * 0.55);
            fit(cx.ui, name, text::TITLE_LG, &person.name, t.ink, 0.5);
            fit(cx.ui, number, text::BODY_LG, &formatted, t.ink_muted, 0.5);
        } else {
            fit(cx.ui, caption, text::TITLE_LG, &formatted, t.ink, 0.5);
        }
        let (controls, caption) = tools.split_bottom(35f32.min(tools.h * 0.22));
        let (actions, edit) = controls.split_bottom(54f32.min(controls.h * 0.45));
        let width = actions.w / if person.named() { 3. } else { 2. };
        let mut offset = 0;
        let ready = self.pending.is_none();
        for item in d.person.iter() {
            if item == 2 && !person.named() {
                continue;
            }
            let (glyph, label) = match item {
                0 => (Icon::IKeypad, l.text("Клавиши", "Keypad")),
                1 => (Icon::ICopy, l.text("Копировать", "Copy")),
                _ if person.favorite => (Icon::IStarSolid, l.text("В избранном", "Starred")),
                _ => (Icon::IStar, l.text("В избранное", "Favorite")),
            };
            let r = Rect::new(
                actions.x + offset as f32 * width,
                actions.y,
                width,
                actions.h,
            );
            offset += 1;
            let (hit, k) = press(cx.ui, id2(cx.id("contact-action"), item as u64), r, ready);
            let tile = r.inset(3.).scale_about(r.center(), 1. - 0.043 * k);
            let fg = if ready { t.accent_text } else { t.ink_faint };
            cx.ui.p.rect(
                tile,
                d.contact_radius,
                Paint::Solid(d.key.color(t).mix(fg, k * 0.095)),
            );
            if tile.h >= 45. {
                let (top, bottom) = tile.inset_xy(2., 4.).split_bottom(22.);
                let side = d.icon.min(top.h);
                cx.ui.icon(glyph, top.center_box(side, side), fg);
                fit(cx.ui, bottom, text::TITLE_SM, label, fg, 0.5);
            } else {
                fit(cx.ui, tile.inset_xy(4., 0.), text::TITLE_SM, label, fg, 0.5);
            }
            if hit.clicked {
                match item {
                    0 => {
                        self.leave(cx);
                        return Some(number);
                    }
                    1 => {
                        let msg = if cx.ui.clipboard.set_text(number.as_str()).is_ok() {
                            l.text("Номер скопирован", "Number copied")
                        } else {
                            l.text("Не удалось скопировать", "Could not copy")
                        };
                        self.note(cx, msg);
                    }
                    _ => {
                        person.favorite = !person.favorite;
                        if !self.commit(cx, Some(person.clone())) {
                            person.favorite = !person.favorite;
                        }
                    }
                }
            }
        }
        let label = if person.named() {
            l.text("Изменить контакт", "Edit contact")
        } else {
            l.text("Добавить контакт", "Add contact")
        };
        if button(cx, "contact-edit", edit, label, t.accent_text, ready) {
            self.edit(cx);
        }
        hint(
            cx,
            caption,
            self.message,
            if person.blocked {
                l.text("Входящие отклоняются", "Incoming calls declined")
            } else {
                ""
            },
        );
        self.moderation(cx, footer, &person);
        None
    }
}
