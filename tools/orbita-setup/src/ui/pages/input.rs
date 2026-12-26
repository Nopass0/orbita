//! Modal diagnostics. Only descriptor numbers are shown. Nothing on this
//! page has a hit target, including the buttons behind it.
use super::*;
use crate::pointer::devices::{Interface, Report, Signal};

impl Canvas<'_> {
    fn interface_role(&self, device: Interface) -> &'static str {
        match device.kind {
            [3, 1, 2] if device.razer() => self.tr("Razer · мышь", "Razer · mouse"),
            [3, 1, 2] => self.tr("Мышь", "Mouse"),
            [3, 1, 1] if device.razer() => self.tr("Razer · клавиатура", "Razer · keyboard"),
            [3, 1, 1] => self.tr("Клавиатура", "Keyboard"),
            [3, ..] if device.razer() => "Razer · HID",
            [3, ..] => "HID",
            [8, ..] => self.tr("Накопитель", "Storage"),
            [9, ..] => self.tr("USB-концентратор", "USB hub"),
            [1, ..] => self.tr("Аудио", "Audio"),
            [14, ..] => self.tr("Видео", "Video"),
            [224, 1, 1] => "Bluetooth USB",
            _ if device.razer() => "Razer",
            _ => self.tr("Устройство USB", "USB device"),
        }
    }

    fn interface_line(&mut self, y: f32, columns: [&str; 3], heading: bool) {
        let r = self.rect(y, INPUT_ROW);
        let widths = [r.w * 0.325, r.w * 0.285, r.w * 0.39];
        let style = if heading { CAP } else { DETAIL };
        let ink = if heading { self.c.hint } else { self.c.text };
        let mut x = r.x;
        for index in INPUT_COLUMNS {
            let col = Rect::new(x + 10., r.y, widths[index] - 12., INPUT_ROW);
            self.p.push_clip(col, 0.);
            self.label(col, columns[index], style, ink);
            self.p.pop_clip();
            x += widths[index];
        }
    }

    pub(super) fn input_info(&mut self) {
        let r = &self.w.input;
        let [w, h] = r.screen;
        self.heading(
            self.tr("Устройства", "Devices"),
            self.tr(
                &format!(
                    "{w} × {h}   ·   UEFI   отн. {}   абс. {}   ·   USB HID  {}",
                    r.relative, r.absolute, r.direct
                ),
                &format!(
                    "{w} × {h}   ·   UEFI   rel. {}   abs. {}   ·   USB HID  {}",
                    r.relative, r.absolute, r.direct
                ),
            ),
        );
        let usb;
        let state = match r.signal {
            Signal::Waiting => self.tr(
                "Подвигайте мышью или коснитесь экрана",
                "Move a mouse or touch the screen",
            ),
            Signal::Usb(d) => {
                let action = if r.pressed {
                    self.tr("Нажатие", "Button down")
                } else {
                    self.tr("Движение", "Movement")
                };
                usb = format!(
                    "{action}  ·  USB HID  {:04X}:{:04X}  /  {}",
                    d.vendor, d.product, d.number
                );
                &usb
            }
            _ if r.pressed => self.tr("Основная кнопка нажата", "Primary button down"),
            Signal::Mouse => self.tr("Получено движение мыши", "Mouse movement received"),
            Signal::Touch => self.tr("Получено касание", "Touch input received"),
        };
        let banner = self.rect(121., 42.);
        self.fill(banner, 14., self.c.accent.with_alpha(0.10));
        self.label(banner.inset_xy(14., 0.), state, BODY, self.c.accent);
        self.interface_line(
            172.,
            [
                self.tr("VID:PID  /  №", "VID:PID  /  IF"),
                self.tr("Класс USB", "USB class"),
                self.tr("Интерфейс", "Interface"),
            ],
            true,
        );
        if r.usb.is_empty() {
            self.label(
                self.rect(226., 32.),
                self.tr(
                    "UEFI не показывает интерфейсы USB.",
                    "UEFI exposes no USB interfaces.",
                ),
                BODY,
                self.c.hint,
            );
        }
        for (i, d) in r
            .usb
            .iter()
            .skip(r.page * Report::ROWS)
            .take(Report::ROWS)
            .enumerate()
        {
            let y = 172. + (i + 1) as f32 * INPUT_ROW;
            if i % 2 == 0 {
                self.fill(self.rect(y, INPUT_ROW), 9., self.c.hint.with_alpha(0.07));
            }
            let [a, b, c] = d.kind;
            self.interface_line(
                y,
                [
                    &format!("{:04X}:{:04X}  /  {}", d.vendor, d.product, d.number),
                    &format!("{a:02X} {b:02X} {c:02X}"),
                    self.interface_role(*d),
                ],
                false,
            );
        }
        let pages = format!(
            "USB   {}       ↑ ↓   {} / {}",
            r.usb.len(),
            r.page + 1,
            r.pages()
        );
        self.label(self.rect(410., 26.), &pages, DETAIL, self.c.hint);
        self.label(
            self.rect(443., 22.),
            self.tr(
                "F5  Обновить USB      F6  Указатель с клавиатуры",
                "F5  Refresh USB      F6  Mouse keys",
            ),
            CAP,
            self.c.accent,
        );
        let help = if self.w.page == Page::Home {
            self.tr(
                "F8  Сменить разрешение      Esc  Вернуться",
                "F8  Change resolution      Esc  Back",
            )
        } else {
            self.tr("Esc  Вернуться", "Esc  Back")
        };
        self.label(self.rect(467., 22.), help, CAP, self.c.hint);
    }
}
