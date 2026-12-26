//! One geometric model for taps and painting, on a small restored window
//! as well as a full height portrait screen.
use super::*;
use alloc::string::ToString;

const DIGITS: [char; 12] = ['1', '2', '3', '4', '5', '6', '7', '8', '9', '+', '0', '⌫'];
const LETTERS: [&str; 12] = [
    "", "ABC", "DEF", "GHI", "JKL", "MNO", "PQRS", "TUV", "WXYZ", "", "", "",
];

struct Pad {
    tile: f32,
    column: f32,
    row: f32,
    center: Vec2,
}

impl Pad {
    fn new(area: Rect, d: design::Design) -> Self {
        let tile = d
            .size
            .min(area.w / (3. + 2. * d.pitch / d.size))
            .min(area.h / (4. + 3. * d.gap / d.size))
            .max(0.);
        let row = tile * (1. + d.gap / d.size);
        let column = tile * (1. + d.pitch / d.size);
        Self {
            tile,
            column,
            row,
            center: area.center(),
        }
    }

    fn rect(&self, index: usize) -> Rect {
        let x = self.center.x + (index % 3) as f32 * self.column - self.column;
        let y = self.center.y + ((index / 3) as f32 - 1.5) * self.row;
        Rect::new(
            x - self.tile * 0.5,
            y - self.tile * 0.5,
            self.tile,
            self.tile,
        )
    }
}

impl PhoneApp {
    pub(super) fn pad(&mut self, cx: &mut AppCx, r: Rect, call: Option<Call>) {
        let d = cx.ui.views.phone;
        let t = cx.ui.theme;
        let pad = Pad::new(r, d);
        let tones = call.is_some();
        let busy = tones && cx.stats.devices.radio.is_none_or(|r| r.busy);
        let key = id2(
            cx.id("phone-pad"),
            call.map_or(0, |c| c.sequence.wrapping_add(1)),
        );
        for (slot, item) in d.keys.iter().enumerate() {
            let key = id2(key, item as u64);
            let symbol = match (item, tones) {
                (9, true) => '*',
                (11, true) => '#',
                _ => DIGITS[item],
            };
            let r = pad.rect(slot);
            let enabled = !busy
                && match symbol {
                    '⌫' => !self.number.is_empty(),
                    '+' => self.number.is_empty(),
                    _ => true,
                };
            let (hit, k) = press(cx.ui, key, r, enabled);
            let shape = r.scale_about(r.center(), 1. - k * 0.07);
            let face = d.key.color(t).mix(t.ink, 0.16 * k);
            let ink = if !enabled { t.ink_faint } else { t.ink };
            let size = d.digit.min(shape.h * 0.5);
            cx.ui.p.rect(shape, shape.h * d.radius, Paint::Solid(face));
            if symbol == '⌫' {
                let size = (size * 0.83).max(12.);
                let icon = shape.center_box(size, size);
                cx.ui.icon_w(Icon::IErase, icon, ink, 1.14);
                self.backspace(cx, hit);
            } else {
                let letters = if d.letters && shape.h >= 47. {
                    LETTERS[item]
                } else {
                    ""
                };
                let letter_size = d.small.min(shape.h * 0.17);
                let style = TextStyle {
                    size,
                    line: size * 1.09,
                    tracking: -0.6,
                    ..text::BODY_LG
                };
                let digits = shape.translate(Vec2::new(
                    0.,
                    if letters.is_empty() {
                        0.
                    } else {
                        -letter_size * 0.65
                    },
                ));
                cx.ui
                    .p
                    .text_in(digits, &style, &symbol.to_string(), ink, 0.5);
                if !letters.is_empty() {
                    let sub = TextStyle {
                        size: letter_size,
                        line: letter_size * 1.2,
                        tracking: 1.4,
                        ..text::TITLE_SM
                    };
                    cx.ui.p.text_in(
                        shape.translate(Vec2::new(0., size * 0.55)),
                        &sub,
                        letters,
                        ink,
                        0.5,
                    );
                }
                if hit.clicked {
                    if tones {
                        self.tone(cx, symbol);
                    } else {
                        self.input(symbol);
                    }
                }
            }
        }
    }

    fn backspace(&mut self, cx: &mut AppCx, hit: crate::ui::Resp) {
        let now = cx.ui.now;
        if hit.pressed {
            self.erase = Some((now + 0.46, false));
        }
        if hit.down && hit.hovered {
            if self.erase.is_some_and(|(due, _)| now >= due) {
                self.number.pop();
                self.erase = Some((now + 0.09, true));
            }
            cx.ui.anims.mark_active();
        } else {
            if hit.clicked && !self.erase.is_some_and(|(_, fired)| fired) {
                self.number.pop();
            }
            self.erase = None;
        }
    }

    pub(super) fn keypad(&mut self, cx: &mut AppCx, r: Rect, radio: Option<Radio>) {
        let l = cx.settings.language;
        let d = cx.ui.views.phone;
        let t = cx.ui.theme;
        let (head, r) = r.split_top(50f32.min(r.h * 0.10));
        service(cx, head, radio);
        let gutter = (r.h * 0.05).min(d.gap * 2.8);
        let (body, footer) = r.split_bottom((d.button + 2. * gutter).min(r.h * 0.222));
        let pad_height = (d.size * 4. + d.gap * 3.).min(body.h * 0.79);
        let (value, buttons) = body.split_bottom(pad_height);
        let caption_h = if value.h > 58. {
            30f32.min(value.h * 0.35)
        } else {
            0.
        };
        let center = value.center().y;
        let height = (d.number * 1.24).min(value.h - caption_h);
        let line = Rect::new(
            value.x,
            center - (height + caption_h) * 0.5,
            value.w,
            height,
        );
        let status = if let Some((s, _)) = self.status {
            s
        } else if radio.is_some_and(|r| r.busy) {
            l.text("Запрос…", "Requesting…")
        } else if radio.is_some_and(|r| r.simulated) {
            l.text("Тестовая линия · Без аудио", "Test line · No audio")
        } else {
            ""
        };
        if self.number.is_empty() {
            let hint = l.text("Введите номер", "Enter number");
            let style = TextStyle {
                size: (height * 0.63).min(31.),
                line: height,
                ..text::TITLE_LG
            };
            fit(cx.ui, line, style, hint, t.ink_muted, 0.5);
        } else {
            let size = d.number.min(height * 0.83);
            let style = TextStyle {
                size,
                line: height,
                tracking: -0.95,
                ..text::BODY_LG
            };
            fit(
                cx.ui,
                line,
                style,
                &display_number(&self.number),
                t.ink,
                0.5,
            );
        }
        if caption_h > 0.
            && self.status.is_none()
            && !radio.is_some_and(|r| r.busy)
            && let Some(number) = Number::parse(&self.number)
        {
            let button = Rect::new(value.x, line.bottom(), value.w, caption_h);
            let name = self
                .people
                .name(number)
                .unwrap_or_else(|| l.text("Сохранить или заблокировать", "Save or block number"));
            let (hit, k) = press(cx.ui, cx.id("dialer-person-button"), button, true);
            fit(
                cx.ui,
                button,
                text::TITLE_SM,
                name,
                t.accent_text.fade(1. - k * 0.35),
                0.5,
            );
            if hit.clicked {
                self.people.show(cx, Some(number));
            }
        } else if caption_h > 0. {
            let tint = if self.status.is_some() {
                t.accent_text
            } else {
                t.ink_muted
            };
            fit(
                cx.ui,
                Rect::new(value.x, line.bottom(), value.w, caption_h),
                text::BODY_MD,
                status,
                tint,
                0.5,
            );
        }
        self.pad(cx, buttons, None);
        let size = d.button.min(footer.h * 0.82).min(r.w / 3.);
        let n = d.tools.iter().len() as f32;
        let step = (d.size + d.pitch).min(r.w / n);
        let number = Number::parse(&self.number);
        let ready = number
            .map(Action::Dial)
            .is_some_and(|a| radio.is_some_and(|r| a.allowed(r)));
        let redial = self.number.is_empty()
            && cx
                .stats
                .recent_calls
                .iter()
                .any(|e| !e.call.incoming && e.call.number.is_some());
        for (i, item) in d.tools.iter().enumerate() {
            let key = id2(cx.id("idle-actions"), item as u64);
            let area = footer
                .center_box(size, size)
                .translate(Vec2::new(step * (i as f32 + 0.5 - n * 0.5), 0.));
            let side = area.center_box(size.min(56.), size.min(56.));
            match item {
                0 => {
                    if icon(
                        cx.ui,
                        key,
                        side,
                        Icon::IPaste,
                        l.text("Вставить номер", "Paste number"),
                        true,
                        None,
                    ) {
                        self.paste(cx);
                    }
                }
                1 => {
                    let label = if redial {
                        l.text("Вернуть последний номер", "Show last number")
                    } else {
                        l.text("Позвонить", "Call")
                    };
                    if icon(
                        cx.ui,
                        key,
                        area,
                        Icon::IPhone,
                        label,
                        ready || redial,
                        Some(d.accept.color(t)),
                    ) {
                        self.dial(cx, radio);
                    }
                }
                _ => {
                    if icon(
                        cx.ui,
                        key,
                        side,
                        Icon::ICopy,
                        l.text("Скопировать номер", "Copy number"),
                        number.is_some(),
                        None,
                    ) {
                        self.copy(cx, number);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_key_inside_the_pad_has_a_separate_target() {
        let d = crate::shell::skin_views::Views::default().phone;
        for (w, h) in [(212., 175.), (332., 313.), (444., 420.), (1200., 765.)] {
            let area = Rect::new(17., 90., w, h);
            let pad = Pad::new(area, d);
            for i in 0..12 {
                let r = pad.rect(i);
                assert!(r.x >= area.x - 0.01 && r.y >= area.y - 0.01);
                assert!(r.right() <= area.right() + 0.01 && r.bottom() <= area.bottom() + 0.01);
                for j in 0..i {
                    assert!(r.intersect(&pad.rect(j)).is_empty());
                }
            }
        }
    }
}
