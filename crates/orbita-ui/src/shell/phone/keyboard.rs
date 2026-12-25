//! Phone keys share the focused app's regular hardware-key path.
use super::*;
use crate::ui::Resp;

fn push(ui: &mut Ui, key: Key) {
    ui.input.keys.push(KeyEvent {
        key,
        down: true,
        mods: Default::default(),
    });
}

impl Phone {
    fn rows(&self) -> [&'static str; 3] {
        match (self.symbols, self.shift, self.russian) {
            (true, false, _) => ["1234567890", "-/:;()$&@", "+=_*#?!.,'"],
            (true, true, _) => ["[]{}<>^%~|", "\\\"'\u{60}!?@#$", "&*()+-,./:"],
            (_, _, true) => ["йцукенгшщзхъ", "фывапролджэё", "ячсмитьбю."],
            _ => ["qwertyuiop", "asdfghjkl", "zxcvbnm./"],
        }
    }

    fn toggle_shift(&mut self, now: f64) {
        if self.caps {
            self.caps = false;
            self.shift = false;
            self.last_shift = None;
        } else if self.shift
            && !self.symbols
            && self
                .last_shift
                .is_some_and(|t| (0.0..=0.45).contains(&(now - t)))
        {
            self.caps = true;
            self.last_shift = None;
        } else {
            self.shift = !self.shift;
            self.last_shift = Some(now);
        }
    }

    /// Keep navigation tied to motion independently of display refresh.
    fn space(&mut self, ui: &mut Ui, resp: Resp) -> bool {
        if resp.pressed {
            self.space_drag = Some((ui.mouse.x, false));
        }
        if resp.down
            && let Some((x, moved)) = &mut self.space_drag
        {
            let delta = ui.mouse.x - *x;
            let unit = if *moved { 11. } else { 16. };
            let steps = ((delta.abs() / unit) as usize).min(20);
            for _ in 0..steps {
                push(ui, if delta < 0. { Key::Left } else { Key::Right });
            }
            if steps != 0 {
                *moved = true;
                *x += steps as f32 * if delta < 0. { -unit } else { unit };
            }
        }
        if !resp.down {
            let moved = self.space_drag.take().is_some_and(|v| v.1);
            return resp.clicked && !moved;
        }
        false
    }

    fn delete(&mut self, ui: &mut Ui, resp: Resp) {
        if resp.pressed {
            push(ui, Key::Backspace);
            self.delete_due = Some(ui.now + 0.46);
        }
        if !resp.down || !resp.hovered {
            self.delete_due = None;
        } else if let Some(due) = &mut self.delete_due {
            ui.anims.mark_active();
            if ui.now >= *due {
                // Never burst a queue of destructive edits after a slow frame.
                push(ui, Key::Backspace);
                *due = ui.now + 0.065;
            }
        }
    }

    pub(in crate::shell) fn keyboard(&mut self, ui: &mut Ui, area: Rect, style: skin::Style) {
        let t = ui.theme;
        ui.layer(700, area);
        ui.p.rect(area, 0., Paint::Solid(t.surface_sunken));
        let mut action = None;
        let step = (area.h - 8.) / 4.;
        for (row, keys) in self.rows().iter().enumerate() {
            let w = (area.w - 12.) / keys.chars().count() as f32;
            for (i, ch) in keys.chars().enumerate() {
                let r = Rect::new(
                    area.x + 6. + w * i as f32,
                    area.y + 4. + row as f32 * step,
                    w,
                    step,
                );
                let c = if self.shift && !self.symbols {
                    ch.to_uppercase().next().unwrap_or(ch)
                } else {
                    ch
                };
                if self
                    .key(ui, style, row * 32 + i, r, c.encode_utf8(&mut [0; 4]))
                    .clicked
                {
                    action = Some(c);
                }
            }
        }
        let labels = [
            if self.symbols {
                if self.russian { "АБВ" } else { "ABC" }
            } else {
                "123"
            },
            if self.russian { "РУ" } else { "EN" },
            if self.symbols {
                if self.shift { "123" } else { "#%+" }
            } else {
                ""
            },
            if self.russian {
                "Пробел"
            } else {
                "Space"
            },
            "",
            "",
        ];
        let unit = (area.w - 12.) / 8.;
        let mut x = area.x + 6.;
        for (i, label) in labels.into_iter().enumerate() {
            let w = if i == 3 { unit * 3. } else { unit };
            let r = Rect::new(x, area.bottom() - step - 3., w, step - 1.);
            let resp = self.key(ui, style, 128 + i, r, label);
            match i {
                0 | 1 if resp.clicked => {
                    if i == 1 {
                        self.russian = !self.russian;
                        self.symbols = false;
                    } else {
                        self.symbols = !self.symbols;
                    }
                    self.shift = false;
                    self.caps = false;
                    self.last_shift = None;
                }
                2 if resp.clicked => self.toggle_shift(ui.now),
                3 => {
                    if self.space(ui, resp) {
                        action = Some(' ');
                    }
                }
                4 => self.delete(ui, resp),
                5 if resp.clicked => push(ui, Key::Enter),
                _ => {}
            }
            x += w;
        }
        if let Some(c) = action {
            ui.input.text.push(c);
            self.shift &= self.caps || self.symbols;
            self.last_shift = None;
        }
    }

    fn key(&self, ui: &mut Ui, style: skin::Style, index: usize, r: Rect, label: &str) -> Resp {
        let t = ui.theme;
        let key = id2(id("phone-key"), index as u64);
        let resp = ui.interact(key, r);
        let primary = index == 133;
        let shift = index == 130;
        let selected = primary || shift && self.shift;
        let special = index >= 128 && index != 131;
        let fill = match (t.mode, special) {
            (ThemeMode::Dark, false) => t.surface_raised.mix(t.ink, 0.17),
            (ThemeMode::Dark, true) => t.surface_raised.mix(t.ink, 0.055),
            (ThemeMode::Light, false) => t.surface_base,
            (ThemeMode::Light, true) => t.surface_sunken.mix(t.ink_muted, 0.18),
        };
        let base = if selected { t.accent } else { fill };
        let press = ui.anim(id2(key, 1), f32::from(resp.down), motion::FAST, Ease::Out);
        let tile = r.inset_xy(style.key_gap.min(r.w * 0.085), style.key_gap);
        let face = tile.translate(Vec2::new(0., 1.7 * press - 1.));
        let radius = style.key_radius.min(tile.w * 0.31).min(tile.h * 0.32);
        ui.p.rect(
            tile.translate(Vec2::new(0., 0.65)),
            radius,
            Paint::Solid(t.shadow.percent(0.30)),
        );
        ui.p.rect_ex(
            face,
            radius.into(),
            Paint::Solid(base.mix(
                if selected { t.ink } else { t.accent },
                press * if selected { 0.14 } else { 1. },
            )),
            1.,
            t.stroke_subtle,
        );
        let ink = if selected {
            t.on_accent
        } else {
            t.ink.mix(t.on_accent, press)
        };
        if index == 132 {
            crate::ui::backspace_icon(ui, face, ink);
        } else if primary || shift && !self.symbols {
            let s = (face.h * 0.48).min(face.w * 0.55).min(24.);
            let p = face.center();
            let at = |x: f32, y: f32| Vec2::new(p.x + s * x, p.y + s * y);
            let mut stroke = |path: &[Vec2]| {
                ui.p.polyline(
                    path,
                    false,
                    (s * 0.084).max(1.2),
                    0.76,
                    Paint::Solid(ink),
                    face,
                )
            };
            if primary {
                stroke(&[
                    at(0.41, -0.34),
                    at(0.41, 0.04),
                    at(0.32, 0.13),
                    at(-0.41, 0.13),
                ]);
                stroke(&[at(-0.16, -0.12), at(-0.41, 0.13), at(-0.16, 0.38)]);
            } else {
                stroke(&[
                    at(0., -0.45),
                    at(-0.46, 0.02),
                    at(-0.22, 0.02),
                    at(-0.22, 0.32),
                    at(0.22, 0.32),
                    at(0.22, 0.02),
                    at(0.46, 0.02),
                    at(0., -0.45),
                ]);
                if self.caps {
                    stroke(&[at(-0.23, 0.48), at(0.23, 0.48)]);
                }
            }
        } else {
            let mut font = if index < 128 {
                tokens::TextStyle {
                    size: style.key_size.min(face.h * 0.62),
                    line: 28.,
                    ..text::LABEL_MD
                }
            } else {
                text::TITLE_SM
            };
            let measured = ui.p.measure(&font, label);
            font.size *= ((face.w - 4.) / measured.max(1.)).min(1.);
            ui.p.text_in(face, &font, label, ink, 0.5);
        }
        resp
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shift_cycles_caps_and_symbol_page_includes_shell_delimiters() {
        let mut p = Phone::default();
        p.toggle_shift(1.);
        p.toggle_shift(1.3);
        assert!(p.caps && p.shift);
        p.toggle_shift(2.);
        assert!(!p.caps && !p.shift);
        p.symbols = true;
        p.toggle_shift(3.);
        let keys = p.rows().concat();
        for ch in "|<>{}[]\\\"".chars() {
            assert!(keys.contains(ch));
        }
    }

    #[test]
    fn dragging_across_space_and_holding_delete_emit_bounded_key_events() {
        let mut phone = Phone::default();
        let mut ui = Ui::new();
        let held = Resp {
            hovered: true,
            down: true,
            ..Default::default()
        };
        let press = Resp {
            pressed: true,
            ..held
        };
        let release = Resp {
            clicked: true,
            ..Default::default()
        };
        ui.mouse = Vec2::new(140., 40.);
        phone.space(&mut ui, press);
        ui.mouse.x = 100.;
        phone.space(&mut ui, held);
        assert!(!phone.space(&mut ui, release));
        assert_eq!(ui.input.keys.len(), 2);
        assert!(ui.input.pressed(Key::Left));
        ui.input.keys.clear();
        phone.delete(&mut ui, press);
        ui.now += 0.19;
        phone.delete(&mut ui, held);
        assert_eq!(ui.input.keys.len(), 1);
        ui.now += 8.;
        phone.delete(&mut ui, held);
        assert_eq!(ui.input.keys.len(), 2);
        phone.delete(&mut ui, release);
        ui.now += 1.;
        phone.delete(&mut ui, held);
        assert_eq!(ui.input.keys.len(), 2);
    }
}
