use super::*;
use crate::{anim::Ease, ui::id2};

impl Group {
    fn glyph(self) -> Icon {
        match self {
            Self::All => Icon::IGrid,
            Self::System => Icon::IOrbit,
            Self::Memory => Icon::IList,
            Self::Display => Icon::IDisplay,
            Self::Gpu => Icon::IFilmstrip,
            Self::Usb => Icon::ILink,
            Self::Pci => Icon::ICode,
            Self::Network => Icon::IWifi,
            Self::Disk => Icon::IDrive,
            Self::Other => Icon::IMore,
        }
    }
}

impl Hardware {
    pub(super) fn groups(&mut self, cx: &mut AppCx, view: &mut Rect) {
        let d = self.design;
        let l = cx.settings.language;
        let t = cx.ui.theme;
        if view.w < d.split {
            let mut options = [""; 10];
            let mut selected = 0;
            let mut count = 0;
            for (slot, i) in d.groups.iter().enumerate() {
                options[slot] = Group::ITEMS[i].label(l);
                if self.group == Group::ITEMS[i] {
                    selected = slot;
                }
                count += 1;
            }
            let r = Rect::new(view.x, view.y, view.w, 34.);
            if let Some(n) = cx
                .ui
                .select(cx.id("device-filter"), r, &options[..count], selected)
                && let Some(i) = d.groups.iter().nth(n)
            {
                self.group = Group::ITEMS[i];
            }
            let dy = r.h + d.gap;
            view.y += dy;
            view.h = (view.h - dy).max(0.);
            return;
        }
        let area = Rect::new(view.x, view.y, d.sidebar, view.h);
        let dy = 42.;
        let height = dy * d.groups.iter().len() as f32;
        let shift = cx
            .ui
            .scroll(cx.id("device-groups"), area, height, &mut self.sidebar);
        cx.ui.push_clip(area, 0.);
        for (n, i) in d.groups.iter().enumerate() {
            let group = Group::ITEMS[i];
            let r = Rect::new(area.x, area.y + n as f32 * dy - shift, area.w - 8., dy - 3.);
            if r.intersect(&area).is_empty() {
                continue;
            }
            let id = id2(cx.id("hardware-tab"), i as u64);
            let response = cx.ui.interact(id, r);
            if response.clicked {
                self.group = group;
            }
            let selected = self.group == group;
            let hover = cx.ui.hover_t(id, response.hovered);
            let fill = if selected {
                t.accent.with_alpha(0.15)
            } else {
                t.ink.with_alpha(hover * 0.07)
            };
            let ink = if selected { t.accent_text } else { t.ink };
            cx.ui.p.rect(r, d.radius.min(12.), Paint::Solid(fill));
            cx.ui.icon(
                group.glyph(),
                Rect::new(r.x + 10., r.center().y - 9., 18., 18.),
                ink,
            );
            cx.ui.p.text_in(
                Rect::new(r.x + 34., r.y, r.w - 66., r.h),
                &text::LABEL_MD,
                group.label(l),
                ink,
                0.,
            );
            cx.ui.p.text_in(
                r.inset_xy(8., 0.),
                &text::LABEL_SM,
                &format!("{}", self.data.counts[i]),
                t.ink_muted,
                1.,
            );
        }
        cx.ui.pop_clip();
        view.x += d.sidebar + d.gap;
        view.w -= d.sidebar + d.gap;
    }

    /// Track only the selected card and its predecessor. Rapid reversal
    /// uses their current heights and never schedules off-screen rows.
    pub(super) fn expand(&mut self, cx: &mut AppCx, next: Option<usize>) {
        if self.active == next {
            return;
        }
        let key = cx.id("hardware-fold");
        if let Some(previous) = self.closing
            && Some(previous) != next
        {
            cx.ui.anims.remove(id2(key, previous as u64));
        }
        if let Some(new) = next
            && self.closing != next
        {
            cx.ui
                .anims
                .start(id2(key, new as u64), 0., 1., 0.19, Ease::Out, cx.ui.now);
        }
        self.closing = self.active;
        self.active = next;
        cx.ui.anims.mark_active();
    }

    pub(super) fn list(&mut self, cx: &mut AppCx, mut view: Rect) {
        let l = cx.settings.language;
        let t = cx.ui.theme;
        let d = self.design;
        let stamp = self
            .message
            .filter(|(_, at)| (0.0..2.4).contains(&(cx.ui.now - at)));
        let sources = self.data.available.iter().filter(|&&v| v).count();
        let note = if let Some((message, _)) = stamp {
            String::from(message)
        } else if self.data.truncated {
            String::from(l.text("Показана часть данных", "Partial report"))
        } else {
            format!("{} {sources} / 4", l.text("Отчёты", "Reports"))
        };
        let head = Rect::new(view.x, view.y, view.w, 32.);
        cx.ui.p.text_in(
            Rect::new(head.x, head.y, head.w * 0.54, head.h),
            &text::TITLE_SM,
            &format!("{} · {}", self.group.label(l), self.filtered.len()),
            t.ink,
            0.,
        );
        cx.ui.p.text_in(
            Rect::new(head.x + head.w * 0.54, head.y, head.w * 0.46, head.h),
            &text::LABEL_SM,
            &note,
            if stamp.is_some() {
                t.accent_text
            } else {
                t.ink_muted
            },
            1.,
        );
        view.y += head.h + 3.;
        view.h -= head.h + 3.;
        if view.is_empty() {
            return;
        }
        if self.filtered.is_empty() {
            let message = if self.query.is_empty() {
                l.text("Нет данных по этой группе", "No data for this category")
            } else {
                l.text("Ничего не найдено", "No matches")
            };
            cx.ui
                .p
                .text_in(view, &text::BODY_MD, message, t.ink_muted, 0.5);
            return;
        }
        let card_width = view.w - 11.;
        let max_chars = (((card_width - 34.) / 7.6) as usize).max(5);
        let key = cx.id("hardware-fold");
        let duration = if cx.ui.look.animations { 0.19 } else { 0. };
        let mut fold = |index: Option<usize>, target: f32| {
            let Some(i) = index else { return (0., 0.) };
            let fraction =
                cx.ui
                    .anims
                    .to(id2(key, i as u64), target, duration, Ease::Out, cx.ui.now);
            let height = self
                .data
                .entries
                .get(i)
                .map(|r| {
                    inventory::lines(&r.detail, max_chars).count() as f32 * 19.
                        + 14.
                        + if matches!(r.hci, Some((_, true))) {
                            44.
                        } else {
                            0.
                        }
                })
                .unwrap_or(0.);
            (fraction, height * fraction)
        };
        let (open, incoming) = fold(self.active, 1.);
        let (close, outgoing) = fold(self.closing, 0.);
        if close <= 0.
            && let Some(i) = self.closing.take()
        {
            cx.ui.anims.remove(id2(key, i as u64));
        }
        let extra = incoming + outgoing;
        let height = (d.row + d.gap) * self.filtered.len() as f32 - d.gap + extra;
        if cx.focused && cx.ui.popup.is_none() {
            for (key, step) in [(Key::PageDown, 1.), (Key::PageUp, -1.)] {
                if cx.ui.input.pressed(key) {
                    self.position += (view.h - d.row).max(d.row) * step;
                }
            }
        }
        let shift = cx
            .ui
            .scroll(cx.id("hardware-list"), view, height, &mut self.position);
        let mut y = view.y - shift;
        let mut selected = self.active;
        cx.ui.push_clip(view, 0.);
        for &index in &self.filtered {
            let entry = &self.data.entries[index];
            let expanded = self.active == Some(index);
            let (progress, height) = if expanded {
                (open, incoming)
            } else if self.closing == Some(index) {
                (close, outgoing)
            } else {
                (0., 0.)
            };
            let card = Rect::new(view.x, y, card_width, d.row + height);
            y = card.bottom() + d.gap;
            if card.bottom() <= view.y {
                continue;
            }
            if card.y >= view.bottom() {
                break;
            }
            let id = id2(cx.id("hardware-entry"), index as u64);
            let target = if matches!(entry.hci, Some((_, true))) {
                Rect::new(card.x, card.y, card.w, d.row)
            } else {
                card
            };
            let response = cx.ui.interact(id, target);
            if response.clicked {
                selected = if expanded { None } else { Some(index) };
            }
            let hover = cx.ui.hover_t(id, response.hovered);
            let mix = (0.09 * progress).max(hover * 0.045);
            cx.ui.p.rect(
                card,
                d.radius,
                Paint::Solid(d.card.color(t).mix(t.accent, mix)),
            );
            if progress > 0. {
                cx.ui
                    .p
                    .stroke_rect(card, d.radius, 1., t.accent_line.fade(progress));
            }
            let center = card.y + d.row * 0.5;
            let symbol = Rect::new(card.x + 13., center - 17., 34., 34.);
            cx.ui
                .p
                .rect(symbol, 11., Paint::Solid(t.accent.with_alpha(0.12)));
            cx.ui
                .icon(entry.group.glyph(), symbol.inset(7.), t.accent_text);
            let row = Rect::new(card.x + 57., center - 21., (card.w - 91.).max(1.), 22.);
            cx.ui
                .p
                .text_in(row, &text::TITLE_SM, &entry.title, t.ink, 0.);
            let preview = Rect::new(row.x, center + 1., row.w, 20.);
            if progress < 1. {
                cx.ui.p.text_in(
                    preview,
                    &text::BODY_SM,
                    &entry.detail,
                    t.ink_muted.fade(1. - progress),
                    0.,
                );
            }
            if progress > 0. {
                cx.ui.p.text_in(
                    preview,
                    &text::LABEL_SM,
                    entry.source,
                    t.accent_text.fade(progress),
                    0.,
                );
            }
            cx.ui.icon(
                if expanded { Icon::IChevU } else { Icon::IChevD },
                Rect::new(card.right() - 29., center - 8., 16., 16.),
                t.ink_muted,
            );
            if progress > 0. {
                cx.ui.p.push_clip(card, d.radius);
                let mut line = Rect::new(card.x + 16., card.y + d.row, card.w - 32., 19.);
                for part in inventory::lines(&entry.detail, max_chars) {
                    cx.ui
                        .p
                        .text_in(line, &text::MONO_SM, part, t.ink.fade(progress), 0.);
                    line.y += 19.;
                }
                cx.ui.p.pop_clip();
                if expanded
                    && progress >= 1.
                    && card.w >= 128.
                    && let Some((instance, true)) = entry.hci
                {
                    let area = Rect::new(card.x + 16., line.y + 4., (card.w - 32.).min(226.), 36.);
                    let label = if area.w >= 190. {
                        l.text("Прочитать свойства", "Read information")
                    } else {
                        l.text("Запросить", "Read")
                    };
                    if cx
                        .ui
                        .button(
                            id2(cx.id("hardware-bt-read"), instance),
                            area,
                            label,
                            ButtonKind::Primary,
                            ButtonSize::Md,
                            None,
                        )
                        .clicked
                        && cx.focused
                        && cx.ui.popup.is_none()
                    {
                        let note = if cx.sys.inspect_usb_hci(instance) {
                            l.text("Запрос отправлен", "Request queued")
                        } else {
                            l.text("Обновите список", "Refresh the list")
                        };
                        self.checked = None;
                        self.message = Some((note, cx.ui.now));
                    }
                }
            }
        }
        cx.ui.pop_clip();
        self.expand(cx, selected);
    }
}
