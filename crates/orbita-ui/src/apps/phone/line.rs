//! Incoming and established calls share the same controller. No simulated
//! microphone, loudspeaker or mute control is shown without an audio route.
use super::*;

impl PhoneApp {
    pub(super) fn tone(&mut self, cx: &mut AppCx, key: char) {
        if let Some(action) = Tone::new(key).map(Action::Tone)
            && cx.stats.devices.radio.is_some_and(|r| action.allowed(r))
        {
            self.sent = self.sent.saturating_add(1);
            cx.requests.push(Request::Mobile(action));
        }
    }

    pub(super) fn call_view(&mut self, cx: &mut AppCx, area: Rect, radio: Radio, call: Call) {
        let t = cx.ui.theme;
        let d = cx.ui.views.phone;
        let l = cx.settings.language;
        let ringing = call.phase == Phase::Incoming;
        let active = call.phase == Phase::Active;
        let code = id2(cx.id("call-line"), call.sequence);
        if !active {
            self.tones = false;
        }
        if cx.focused && cx.ui.popup.is_none() {
            if active
                && self.tones
                && let Some(key) = cx.ui.input.text.chars().next()
            {
                self.tone(cx, key);
            } else if cx.ui.input.ctrl('c') {
                self.copy(cx, call.number);
            }
        }
        let number = call
            .number
            .as_ref()
            .map(Number::as_str)
            .unwrap_or_else(|| l.text("Скрытый номер", "Private number"));
        let display = display_number(number);
        let contact = call.number.and_then(|n| self.people.name(n));
        let heading = if contact.is_some() {
            format!("{} · {display}", carrier(Some(radio), l))
        } else {
            carrier(Some(radio), l)
        };
        let status = match call.phase {
            Phase::Incoming => l.text("Входящий вызов", "Incoming call").into(),
            Phase::Dialing => l.text("Набор номера…", "Calling…").into(),
            Phase::Alerting => l.text("Вызов…", "Ringing…").into(),
            Phase::Held => l.text("На удержании", "On hold").into(),
            Phase::Active => duration(
                ((cx.stats.uptime * 1000.) as u64)
                    .saturating_sub(call.connected.unwrap_or(call.began))
                    / 1000,
            ),
        };
        let (head, rest) = area.split_top(56f32.min(area.h * 0.1));
        fit(cx.ui, head, text::TITLE_SM, &heading, t.ink_muted, 0.5);
        let bottom = (rest.h * 0.062).min(d.inset * 2.);
        let rest = rest.split_bottom(bottom).0;
        let (info, tools) = rest.split_bottom((d.button + 42.).min(rest.h * 0.274));
        let base = if ringing || active {
            d.accept.color(t)
        } else {
            t.accent
        };
        let scale = cx.ui.anim(
            id2(code, 19),
            if self.tones { 1. } else { 0. },
            0.20,
            Ease::Soft,
        );
        let compact = info.h < 228.;
        let middle = info.y + info.h * (0.51 - 0.38 * scale);
        let name_h = d.number.min(info.h * 0.17);
        let s = d.avatar.min(info.h * 0.26).min(info.w * 0.51);
        let full = if compact { 0. } else { s + info.h * 0.08 };
        let name_y = middle + 0.42 * full * (1. - scale);
        if !compact && scale < 0.99 {
            let c = Vec2::new(info.center().x, name_y - name_h * 0.70 - s * 0.76);
            let avatar = Rect::new(c.x - s / 2., c.y - s / 2., s, s);
            cx.ui.p.push_opacity(1. - scale);
            cx.ui.p.push_transform(c, 1. - 0.3 * scale, Vec2::ZERO);
            if ringing && cx.ui.look.animations {
                let phase = ((cx.ui.now * 0.56) % 1.) as f32;
                // Radius is bounded by the reserved avatar margin. These are
                // just two instanced rings and require no offscreen image.
                for offset in [0., 0.5] {
                    let k = (phase + offset) % 1.;
                    let ring = avatar.scale_about(c, 1. + k * 0.62);
                    cx.ui
                        .p
                        .stroke_rect(ring, ring.w / 2., 2.2, base.fade(0.42 * (1. - k)));
                }
                cx.ui.anims.mark_active();
            }
            cx.ui.p.rect(
                avatar,
                s * 0.5,
                Paint::Solid(d.key.color(t).mix(base, 0.115)),
            );
            if let Some(name) = contact {
                contacts::initials(cx.ui, avatar, name, t.ink);
            } else {
                cx.ui.icon_w(
                    if ringing { Icon::IUser } else { Icon::IPhone },
                    avatar.center_box(s * 0.5, s * 0.5),
                    base,
                    1.3,
                );
            }
            cx.ui.p.pop_transform();
            cx.ui.p.pop_opacity();
        }
        let title = Rect::new(area.x, name_y - name_h * 0.6, area.w, name_h * 1.2);
        let number_size = name_h * (1. - 0.32 * scale);
        let format = TextStyle {
            size: number_size,
            line: number_size * 1.06,
            tracking: -0.82,
            ..text::TITLE_LG
        };
        fit(
            cx.ui,
            title,
            format,
            contact.unwrap_or(&display),
            t.ink,
            0.5,
        );
        let caption_h = (name_h * 0.86).min(38.);
        let caption = Rect::new(title.x, title.bottom(), title.w, caption_h);
        fit(
            cx.ui,
            caption,
            text::TITLE_MD,
            &status,
            if active { t.success } else { t.ink_muted },
            0.5,
        );
        if self.tones {
            let body = Rect::new(
                info.x,
                caption.bottom(),
                info.w,
                (info.bottom() - caption.bottom()).max(0.),
            );
            let (row, pad) = body.split_top(33f32.min(body.h * 0.15));
            let masked = "•".repeat(self.sent.min(12));
            fit(cx.ui, row, text::TITLE_MD, &masked, t.ink_muted, 0.5);
            cx.ui.p.push_opacity(scale);
            if scale > 0.7 {
                self.pad(cx, pad.inset_xy(0., 6.), Some(call));
            }
            cx.ui.p.pop_opacity();
        } else if let Some(label) = self.status.map(|v| v.0).or_else(|| {
            radio
                .simulated
                .then(|| l.text("Тестовая линия · Без аудио", "Test line · No audio"))
        }) {
            let hint = Rect::new(info.x, caption.bottom() + 3., info.w, 24.);
            if hint.bottom() < tools.y {
                fit(cx.ui, hint, text::BODY_MD, label, t.ink_muted, 0.5);
            }
        }
        let mode = if ringing { 0 } else { 1 };
        let mut actions = [0; 3];
        let mut count = 0;
        if ringing {
            for item in d.ringing.iter() {
                actions[count] = item;
                count += 1;
            }
        } else {
            for item in d.line.iter() {
                if item == 0 && !active || item == 2 && call.number.is_none() {
                    continue;
                }
                actions[count] = item;
                count += 1;
            }
        }
        let step = (tools.w / count as f32).min(if ringing {
            d.button * 2.34
        } else {
            d.button * 1.67
        });
        for (i, &action) in actions[..count].iter().enumerate() {
            let key = id2(code, 50 + action as u64 + mode * 3);
            let (glyph, label, color, available) = match (ringing, action) {
                (true, 0) => (
                    Icon::IHangup,
                    l.text("Отклонить", "Decline"),
                    Some(d.decline.color(t)),
                    !radio.busy,
                ),
                (true, _) => (
                    Icon::IPhone,
                    l.text("Принять", "Answer"),
                    Some(d.accept.color(t)),
                    !radio.busy,
                ),
                (_, 0) if self.tones => (Icon::IChevD, l.text("Скрыть", "Hide"), None, true),
                (_, 0) => (Icon::IKeypad, l.text("Клавиши", "Keypad"), None, true),
                (_, 1) => (
                    Icon::IHangup,
                    l.text("Завершить", "End call"),
                    Some(d.decline.color(t)),
                    !radio.busy,
                ),
                _ => (Icon::ICopy, l.text("Копировать", "Copy"), None, true),
            };
            let cell = tools
                .center_box(step, tools.h)
                .translate(Vec2::new(step * (i as f32 + 0.5 - count as f32 / 2.), 0.));
            let (slot, label_box) = cell.split_bottom(34f32.min(cell.h * 0.34));
            let size = d.button.min(slot.h).min(slot.w * 0.89);
            let disk = slot.center_box(size, size);
            if color.is_none() {
                cx.ui.p.rect(disk, size * 0.5, Paint::Solid(d.key.color(t)));
            }
            fit(cx.ui, label_box, text::TITLE_SM, label, t.ink, 0.5);
            if icon(cx.ui, key, disk, glyph, label, available, color) {
                match (ringing, action) {
                    (true, 0) | (false, 1) => cx.requests.push(Request::Mobile(Action::HangUp)),
                    (true, 1) => cx.requests.push(Request::Mobile(Action::Answer)),
                    (false, 0) => self.tones = !self.tones,
                    _ => self.copy(cx, call.number),
                }
            }
        }
    }
}
