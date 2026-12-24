use super::*;

impl PhoneApp {
    pub(super) fn recents(&mut self, cx: &mut AppCx, area: Rect) {
        let d = cx.ui.views.phone;
        let t = cx.ui.theme;
        let l = cx.settings.language;
        let (bar, mut list) = area.split_top(68f32.min(area.h * 0.22));
        let empty = cx.stats.recent_calls.is_empty();
        let count = d.history.iter().len();
        let (title, items) = bar.split_right(45. * count as f32);
        fit(
            cx.ui,
            title,
            text::TITLE_LG,
            l.text("Недавние", "Recents"),
            t.ink,
            0.,
        );
        for (index, item) in d.history.iter().enumerate() {
            let key = id2(cx.id("history-tool"), item as u64);
            let spot = Rect::new(items.x + 45. * index as f32, items.y, 45., items.h);
            if item == 0 {
                if icon(
                    cx.ui,
                    key,
                    spot,
                    Icon::ITrash,
                    l.text("Очистить журнал", "Clear recent calls"),
                    !empty,
                    None,
                ) {
                    self.confirm = !self.confirm;
                }
            } else if icon(
                cx.ui,
                key,
                spot,
                Icon::IPalette,
                l.text("Изменить оформление", "Edit design"),
                true,
                None,
            ) {
                Self::style(cx);
            }
        }
        if empty {
            let r = list.center_box(84., 84.).translate(Vec2::new(0., -47.));
            cx.ui.p.rect(r, 42., Paint::Solid(d.key.color(t)));
            cx.ui
                .icon(Icon::IHistory, r.center_box(40., 40.), t.ink_muted);
            fit(
                cx.ui,
                list.translate(Vec2::new(0., 29.)),
                text::TITLE_MD,
                l.text("Пока нет вызовов", "No recent calls"),
                t.ink,
                0.5,
            );
            fit(
                cx.ui,
                list.translate(Vec2::new(0., 57.)),
                text::BODY_MD,
                l.text(
                    "Вызовы хранятся до выхода из системы",
                    "Calls are kept until sign out",
                ),
                t.ink_muted,
                0.5,
            );
            return;
        }
        if self.confirm {
            let (confirm, rest) = list.split_top(61.);
            list = rest;
            let (ok, no) = confirm.split_right(confirm.w * 0.32);
            for (i, (r, label, color)) in [
                (
                    ok,
                    l.text("Удалить все вызовы", "Clear all recents"),
                    t.danger,
                ),
                (no, l.text("Отмена", "Cancel"), t.accent_text),
            ]
            .into_iter()
            .enumerate()
            {
                let key = id2(cx.id("clear-history"), i as u64);
                let (hit, k) = press(cx.ui, key, r, true);
                cx.ui.p.rect(
                    r.inset_xy(2., 6.),
                    17.,
                    Paint::Solid(color.fade(0.12 + 0.15 * k)),
                );
                fit(cx.ui, r.inset(8.), text::TITLE_SM, label, color, 0.5);
                if hit.clicked {
                    self.confirm = false;
                    if i == 0 {
                        cx.requests.push(Request::ClearRecents);
                        self.scroll = 0.;
                    }
                }
            }
        }
        let mut selected = None;
        let recent = &cx.stats.recent_calls;
        list = list.inset_xy(0., 6.);
        let y = cx.ui.scroll(
            cx.id("dialer-scroll"),
            list,
            recent.len() as f32 * d.row,
            &mut self.scroll,
        );
        cx.ui.push_clip(list, 0.);
        for (i, entry) in recent.iter().enumerate() {
            let row = Rect::new(list.x, list.y - y + i as f32 * d.row, list.w, d.row);
            if row.intersect(&list).is_empty() {
                continue;
            }
            let key = id2(cx.id("recent-call"), entry.call.sequence);
            let (body, detail) = row.split_right(42f32.min(row.w * 0.17));
            let (hit, k) = press(
                cx.ui,
                key,
                body,
                entry.call.number.is_some() && !self.confirm,
            );
            let danger = entry.missed();
            let tone = if danger { t.danger } else { t.ink };
            let bg = if danger { t.danger } else { t.accent_text };
            cx.ui.p.rect(row, 16., Paint::Solid(t.accent_soft.fade(k)));
            if let Some(number) = entry.call.number
                && icon(
                    cx.ui,
                    id2(key, 742),
                    detail,
                    Icon::IInfo,
                    l.text("Контакт и блокировка", "Contact and blocking"),
                    !self.confirm,
                    None,
                )
            {
                selected = Some(number);
            }
            let (avatar, right) = body.split_left(59f32.min(body.w * 0.21));
            let badge = avatar.center_box(44., 44.);
            cx.ui.p.rect(badge, 22., Paint::Solid(bg.fade(0.12)));
            cx.ui.icon(
                if danger { Icon::IHangup } else { Icon::IPhone },
                badge.center_box(21., 21.),
                bg,
            );
            let (details, meta) = right.split_right(if entry.clock.is_none() {
                0.
            } else if list.w > 390. {
                77.
            } else {
                55.
            });
            let (title, desc) = details.inset_xy(3., (d.row - 46.) / 2.).split_top(25.);
            let direction = if entry.missed() {
                l.text("Пропущенный", "Missed")
            } else if entry.call.incoming && entry.call.connected.is_none() {
                l.text("Отклонён", "Declined")
            } else if entry.call.incoming {
                l.text("Входящий", "Incoming")
            } else {
                l.text("Исходящий", "Outgoing")
            };
            let label = match entry.duration() {
                Some(secs) => format!("{direction} · {}", duration(secs)),
                None => direction.into(),
            };
            let number = display_number(entry.number(l));
            let name = entry
                .call
                .number
                .and_then(|n| self.people.name(n))
                .unwrap_or(&number);
            fit(cx.ui, title, text::TITLE_MD, name, tone, 0.);
            fit(cx.ui, desc, text::BODY_MD, &label, t.ink_muted, 0.);
            if let Some(clock) = entry.clock {
                let (time, date) = meta.inset_xy(5., (d.row - 46.) / 2.).split_top(25.);
                fit(
                    cx.ui,
                    time,
                    text::TITLE_SM,
                    &format!("{:02}:{:02}", clock.hour, clock.minute),
                    t.ink_muted,
                    1.,
                );
                fit(
                    cx.ui,
                    date,
                    text::BODY_SM,
                    &format!("{:02}.{:02}", clock.day, clock.month),
                    t.ink_faint,
                    1.,
                );
            }
            cx.ui
                .p
                .rect(right.split_bottom(1.).1, 0., Paint::Solid(t.stroke_subtle));
            if hit.clicked
                && let Some(n) = entry.call.number
            {
                self.number = n.as_str().into();
                self.history = false;
                self.status = None;
            }
        }
        cx.ui.pop_clip();
        if let Some(number) = selected {
            self.people.show(cx, Some(number));
        }
    }
}
