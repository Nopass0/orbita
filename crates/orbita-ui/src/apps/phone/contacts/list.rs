use super::*;

impl People {
    pub(super) fn list(&mut self, cx: &mut AppCx, area: Rect) {
        let t = cx.ui.theme;
        let d = cx.ui.views.phone;
        let l = cx.settings.language;
        let bar_h = (area.h * 0.19).min(66.);
        let (bar, body) = area.split_top(bar_h);
        let width = 45f32.min(area.w * 0.18);
        let (title, tools) = bar.split_right(width * 2.);
        fit(
            cx.ui,
            title,
            text::TITLE_LG,
            l.text("Контакты", "Contacts"),
            t.ink,
            0.,
        );
        for (i, item) in d.directory.iter().enumerate() {
            let hit = Rect::new(tools.x + i as f32 * width, tools.y, width, tools.h);
            let (glyph, label) = if item == 0 {
                (Icon::IPlus, l.text("Новый контакт", "New contact"))
            } else {
                (Icon::IPalette, l.text("Изменить оформление", "Edit design"))
            };
            if icon(
                cx.ui,
                id2(cx.id("contact-list-tools"), item as u64),
                hit,
                glyph,
                label,
                true,
                None,
            ) {
                if item == 0 {
                    self.selected = None;
                    self.edit(cx);
                    return;
                }
                PhoneApp::style(cx);
            }
        }
        let control = (body.h * 0.223).min(54.);
        let (search, body) = body.split_top(control);
        let (filter, body) = body.split_top(control);
        let search = search.inset_xy(1., 4.);
        let (_, invalid) = cx.ui.filtered_field(
            cx.id("contact-search"),
            search,
            &mut self.query,
            l.text("Имя или номер", "Name or number"),
            Some(Icon::ISearch),
            NAME_BYTES,
            &acceptable,
        );
        if self.query.text != self.applied {
            self.rows();
        }
        if invalid {
            self.note(cx, l.text("До 64 символов", "Up to 64 characters"));
        }
        let mut scopes = [Scope::Names; 3];
        let mut labels = [""; 3];
        for (i, item) in d.filter.iter().enumerate() {
            let (scope, label) = match item {
                0 => (Scope::Names, l.text("Все", "All")),
                1 => (Scope::Stars, l.text("Избранные", "Favorites")),
                _ => (Scope::Blocked, l.text("Блок-лист", "Blocked")),
            };
            scopes[i] = scope;
            labels[i] = label;
        }
        let mut selected = scopes.iter().position(|s| *s == self.scope).unwrap_or(0);
        if cx.ui.segmented(
            cx.id("contact-filter"),
            filter.inset_xy(1., 5.),
            &labels,
            &mut selected,
        ) {
            self.scope = scopes[selected];
            self.rows();
        }
        let (list, footer) = body.split_bottom(31f32.min(body.h * 0.12));
        let list = list.inset_xy(0., 4.);
        if self.rows.is_empty() {
            let message = if !self.query.text.is_empty() {
                l.text("Совпадений нет", "No matching contacts")
            } else {
                match self.scope {
                    Scope::Names => l.text(
                        "Нажмите +, чтобы добавить контакт",
                        "Tap + to add a contact",
                    ),
                    Scope::Stars => {
                        l.text("Отметьте звезду в карточке", "Tap the star on a contact")
                    }
                    Scope::Blocked => l.text("Нет заблокированных номеров", "No blocked callers"),
                }
            };
            let center = list.center_box(list.w, 127f32.min(list.h));
            let (symbol, title) = center.split_bottom(40f32.min(center.h * 0.4));
            let size = 62f32.min(symbol.h);
            let tile = symbol.center_box(size, size);
            cx.ui.p.rect(tile, size / 2., Paint::Solid(d.key.color(t)));
            cx.ui.icon(
                match self.scope {
                    Scope::Names => Icon::IUser,
                    Scope::Stars => Icon::IStar,
                    Scope::Blocked => Icon::IShield,
                },
                tile.center_box(size * 0.51, size * 0.51),
                t.accent_text,
            );
            fit(cx.ui, title, text::BODY_LG, message, t.ink_muted, 0.5);
            return;
        }
        let count = format!("{} · {}", l.text("Показано", "Shown"), self.rows.len());
        hint(cx, footer, self.message, &count);
        let Some(book) = &self.book else {
            return;
        };
        let h = d.contact_height;
        let offset = cx.ui.scroll(
            cx.id("contact-scroll"),
            list,
            self.rows.len() as f32 * h,
            &mut self.offset,
        );
        cx.ui.push_clip(list, 0.);
        let mut open = None;
        let start = (offset.max(0.) / h) as usize;
        for (i, index) in self.rows.iter().copied().enumerate().skip(start) {
            let row = Rect::new(list.x, list.y + i as f32 * h - offset, list.w, h);
            if row.y >= list.bottom() {
                break;
            }
            let person = &book.list()[index];
            let (hit, k) = press(cx.ui, id2(cx.id("contact-item"), index as u64), row, true);
            if hit.clicked {
                open = Some(person.number);
            }
            cx.ui
                .p
                .rect(row, d.contact_radius, Paint::Solid(t.accent_soft.fade(k)));
            let size = d.contact_avatar.min(h - 12.).min(list.w * 0.21);
            let (badge, rest) = row.split_left(size + 18.);
            avatar(cx.ui, badge.center_box(size, size), person);
            let (text_area, flag) = rest.split_right(34.);
            let side = 19.;
            let (glyph, tint) = if person.blocked {
                (Icon::IShield, t.danger)
            } else if person.favorite {
                (Icon::IStarSolid, t.accent_text)
            } else {
                (Icon::IChevR, t.ink_faint)
            };
            cx.ui.icon(glyph, flag.center_box(side, side), tint);
            let (name, detail) = text_area.inset_xy(2., (h - 46.) * 0.5).split_top(25.);
            let n = display_number(person.number.as_str());
            let (primary, secondary) = if person.named() {
                (person.name.as_str(), n.as_str())
            } else {
                (n.as_str(), l.text("Заблокирован", "Blocked"))
            };
            fit(cx.ui, name, text::TITLE_MD, primary, t.ink, 0.);
            fit(cx.ui, detail, text::BODY_MD, secondary, t.ink_muted, 0.);
            cx.ui
                .p
                .rect(rest.split_bottom(1.).1, 0., Paint::Solid(t.stroke_subtle));
        }
        cx.ui.pop_clip();
        if let Some(n) = open {
            self.selected = Some(n);
            self.navigate(cx, Screen::Card);
        }
    }
}
