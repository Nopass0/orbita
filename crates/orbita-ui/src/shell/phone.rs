//! Single-pointer portrait shell. System swipes start outside the app clip.
//! A foreground app owns its normal input and keeps its state on return home.
use super::*;
use crate::input::KeyEvent;

const TOP: f32 = 50.;
const BOTTOM: f32 = 54.;
const KEYS: f32 = 244.;

#[derive(Default)]
pub(super) struct Phone {
    start: Option<(Vec2, f64)>,
    recent: bool,
    scroll: f32,
    keyboard: bool,
    symbols: bool,
    russian: bool,
    shift: bool,
}

#[derive(PartialEq, Debug)]
enum Gesture {
    Home,
    Center,
    Recent,
}

impl Phone {
    fn gesture(&mut self, ui: &Ui) -> Option<Gesture> {
        let screen = ui.screen();
        if ui.left_pressed() {
            self.start = screen.contains(ui.mouse).then_some((ui.mouse, ui.now));
        }
        if !ui.left_released() {
            return None;
        }
        let (start, time) = self.start.take()?;
        let dy = ui.mouse.y - start.y;
        let dx = (ui.mouse.x - start.x).abs();
        let tap = dx < 12. && dy.abs() < 12.;
        if start.y < TOP && (tap || (dy > 48. && dy > dx)) {
            return Some(Gesture::Center);
        }
        if start.y >= screen.h - BOTTOM {
            if -dy > 54. && -dy > dx {
                return Some(if ui.now - time > 0.65 {
                    Gesture::Recent
                } else {
                    Gesture::Home
                });
            }
            if tap && (start.x - screen.center().x).abs() < 78. {
                return Some(if ui.now - time > 0.45 {
                    Gesture::Recent
                } else {
                    Gesture::Home
                });
            }
        }
        None
    }

    fn keyboard(&mut self, ui: &mut Ui, area: Rect) {
        let t = ui.theme;
        ui.layer(700, area);
        ui.p.rect(area, 0., Paint::Solid(t.surface_sunken));
        let rows = if self.symbols {
            ["1234567890", "-/:;()$&@", "+=_*#?!.,'"]
        } else if self.russian {
            ["йцукенгшщзхъ", "фывапролджэё", "ячсмитьбю."]
        } else {
            ["qwertyuiop", "asdfghjkl", "zxcvbnm./"]
        };
        let mut action = None;
        for (i, row) in rows.iter().enumerate() {
            let width = (area.w - 12.) / row.chars().count() as f32;
            for (j, ch) in row.chars().enumerate() {
                let r = Rect::new(
                    area.x + 6. + width * j as f32,
                    area.y + 4. + i as f32 * 59.,
                    width,
                    59.,
                );
                let glyph = if self.shift {
                    ch.to_uppercase().next().unwrap_or(ch)
                } else {
                    ch
                };
                if key(ui, i * 32 + j, r, glyph.encode_utf8(&mut [0; 4])) {
                    action = Some(glyph);
                }
            }
        }
        let labels = [
            if self.symbols { "ABC" } else { "123" },
            if self.russian { "РУ" } else { "EN" },
            if self.shift { "Aa" } else { "aa" },
            if self.russian {
                "Пробел"
            } else {
                "Space"
            },
            "Del",
            "Enter",
        ];
        let unit = (area.w - 12.) / 8.;
        let mut x = area.x + 6.;
        for (i, label) in labels.into_iter().enumerate() {
            let w = if i == 3 { unit * 3. } else { unit };
            if key(
                ui,
                128 + i,
                Rect::new(x, area.bottom() - 62., w, 58.),
                label,
            ) {
                match i {
                    0 => self.symbols = !self.symbols,
                    1 => {
                        self.russian = !self.russian;
                        self.symbols = false;
                    }
                    2 => self.shift = !self.shift,
                    3 => action = Some(' '),
                    _ => ui.input.keys.push(KeyEvent {
                        key: if i == 4 { Key::Backspace } else { Key::Enter },
                        down: true,
                        mods: Default::default(),
                    }),
                }
            }
            x += w;
        }
        if let Some(ch) = action {
            ui.input.text.push(ch);
            self.shift = false;
        }
    }
}

fn key(ui: &mut Ui, index: usize, r: Rect, label: &str) -> bool {
    let t = ui.theme;
    let resp = ui.interact(id2(id("phone-key"), index as u64), r);
    ui.p.rect(
        r.inset(3.),
        10.,
        Paint::Solid(if resp.down { t.accent } else { t.surface_base }),
    );
    ui.p.text_in(
        r,
        &text::TITLE_MD,
        label,
        if resp.down { t.on_accent } else { t.ink },
        0.5,
    );
    resp.clicked
}

impl Desktop {
    /// Use the single-app portrait shell with a touch keyboard and edge gestures.
    /// The host supplies the viewport and maps tablet coordinates into it.
    pub fn enable_phone(&mut self) {
        self.phone = Some(Phone::default());
        self.welcomed = true;
    }

    pub(super) fn draw_phone(&mut self) {
        let mut phone = self.phone.take().unwrap_or_default();
        let screen = self.ui.screen();
        let t = self.ui.theme;
        let language = self.settings.language;
        let gesture = phone.gesture(&self.ui);
        if self.launcher.open {
            self.launcher.open = false;
            self.focused = None;
            phone.recent = false;
        }
        match gesture {
            Some(Gesture::Center) => {
                self.center_open = !self.center_open;
            }
            Some(Gesture::Home | Gesture::Recent) => {
                phone.keyboard = false;
                self.center_open = false;
                phone.recent = gesture == Some(Gesture::Recent) && !self.windows.is_empty();
                self.focused = None;
                self.ui.focus = None;
            }
            None => {}
        }
        let active = self.focused.and_then(|wid| {
            self.windows
                .iter()
                .position(|w| w.id == wid && !w.closing && !w.minimized)
        });
        if active.is_none() {
            phone.keyboard = false;
        }
        if active.is_some() {
            phone.recent = false;
        }
        let bottom = Rect::new(0., screen.h - BOTTOM, screen.w, BOTTOM);
        self.ui.layer(600, bottom);
        self.ui.p.rect(bottom, 0., Paint::Solid(t.surface_base));
        self.ui
            .p
            .rect(bottom.center_box(134., 6.), 3., Paint::Solid(t.ink));
        let recent = Rect::new(14., bottom.y, 58., BOTTOM);
        self.ui
            .icon(Icon::IRestore, recent.center_box(22., 22.), t.ink);
        if self.ui.interact(id("phone-recent"), recent).clicked {
            self.focused = None;
            self.center_open = false;
            self.ui.focus = None;
            phone.keyboard = false;
            phone.recent = !phone.recent && !self.windows.is_empty();
        }
        let right = Rect::new(screen.w - 82., bottom.y, 74., BOTTOM);
        let label = if active.is_none() {
            language.text("Тема", "Theme")
        } else if phone.keyboard {
            language.text("Скрыть", "Hide")
        } else {
            "ABC"
        };
        self.ui
            .p
            .text_in(right, &text::LABEL_MD, label, t.accent_text, 0.5);
        if self.ui.interact(id("phone-keys"), right).clicked {
            if active.is_none() {
                self.settings.mode = if self.settings.mode == ThemeMode::Dark {
                    ThemeMode::Light
                } else {
                    ThemeMode::Dark
                };
            } else {
                phone.keyboard = !phone.keyboard;
            }
        }
        let mut area = Rect::new(0., TOP, screen.w, (bottom.y - TOP).max(1.));
        if phone.keyboard {
            let h = KEYS.min(area.h * 0.48);
            if h >= KEYS {
                area.h -= h;
                phone.keyboard(&mut self.ui, Rect::new(0., area.bottom(), area.w, h));
            } else {
                phone.keyboard = false;
            }
        }
        let top = Rect::new(0., 0., screen.w, TOP);
        self.ui.layer(600, top);
        self.ui.p.rect(top, 0., Paint::Solid(t.surface_base));
        let clock = chrome::clock_text(
            self.sys
                .clock()
                .map(|c| chrome::local_time(c, self.settings.utc_offset)),
            self.stats.uptime,
        );
        let time = clock.split_whitespace().last().unwrap_or("");
        self.ui.p.text_in(
            Rect::new(24., 0., 96., TOP),
            &text::TITLE_SM,
            time,
            t.ink,
            0.,
        );
        let title = active.map_or("Orbita", |index| {
            self.ui.locale.app(self.windows[index].app.kind(), language)
        });
        self.ui.p.text_in(top, &text::TITLE_SM, title, t.ink, 0.5);
        self.ui
            .icon(Icon::IBell, Rect::new(screen.w - 48., 14., 22., 22.), t.ink);
        if !self.notices.is_empty() {
            self.ui.p.rect(
                Rect::new(screen.w - 30., 12., 8., 8.),
                4.,
                Paint::Solid(t.accent),
            );
        }
        // A soft-key press is on a different layer from the focused text field.
        // Preserve that field just as a physical keyboard would.
        let keyboard_focus = (self.ui.left_pressed() && self.ui.mouse.y >= area.bottom())
            .then_some(self.ui.focus).flatten();
        self.ui.push_clip(area, 0.);
        self.ui.layer(100, area);
        if let Some(idx) = self.focused.and(active) {
            let window = &mut self.windows[idx];
            let k = self
                .ui
                .anims
                .get(win_key(window.id, 1), self.ui.now)
                .unwrap_or(1.);
            if k < 1. {
                self.ui.anims.mark_active();
            }
            self.ui.p.push_transform(
                area.center(),
                0.97 + 0.03 * k,
                Vec2::new(0., (1. - k) * 40.),
            );
            self.ui.p.rect(
                area,
                0.,
                Paint::Solid(window.app.tinted_bg(&self.ui).unwrap_or(t.surface_base)),
            );
            let mut cx = AppCx {
                ui: &mut self.ui,
                sys: self.sys.as_mut(),
                settings: &mut self.settings,
                stats: &self.stats,
                requests: &mut self.requests,
                focused: !self.center_open,
                wid: win_key(window.id, 0),
            };
            if window.app.title_bar_width() > 0. {
                window
                    .app
                    .title_bar(&mut cx, Rect::new(12., area.y + 4., area.w - 24., 42.));
                area.y += 50.;
                area.h -= 50.;
            }
            window.app.ui(&mut cx, area);
            cx.ui.p.pop_transform();
        } else if phone.recent {
            self.phone_recents(&mut phone, area);
        } else {
            self.phone_home(&clock, area);
        }
        self.ui.pop_clip();
        if let Some(field) = keyboard_focus { self.ui.focus = Some(field); }
        self.phone = Some(phone);
    }

    fn phone_home(&mut self, clock: &str, r: Rect) {
        let t = self.ui.theme;
        let lang = self.settings.language;
        let head = (r.h * 0.25).min(205.);
        let card = Rect::new(24., r.y + 18., r.w - 48., head - 24.);
        self.ui
            .p
            .rect(card, 28., Paint::Solid(t.surface_base.with_alpha(0.89)));
        let (day, time) = clock.rsplit_once(' ').unwrap_or(("", clock));
        self.ui.p.text_in(
            Rect::new(card.x, card.center().y - 47., card.w, 60.),
            &text::DISPLAY_XL,
            time,
            t.ink,
            0.5,
        );
        self.ui.p.text_in(
            Rect::new(card.x, card.center().y + 19., card.w, 28.),
            &text::TITLE_SM,
            day,
            t.ink_muted,
            0.5,
        );
        let grid = Rect::new(
            24.,
            r.y + head + 16.,
            r.w - 48.,
            (r.h - head - 32.).min(500.),
        );
        self.ui
            .p
            .rect(grid, 28., Paint::Solid(t.surface_base.with_alpha(0.89)));
        let cw = (grid.w - 16.) / 3.;
        let ch = (grid.h - 16.) / 3.;
        let mut open = None;
        for (idx, kind) in [
            AppKind::Browser,
            AppKind::Files,
            AppKind::Editor,
            AppKind::Calculator,
            AppKind::Video,
            AppKind::Terminal,
            AppKind::Packages,
            AppKind::Settings,
            AppKind::About,
        ]
        .into_iter()
        .enumerate()
        {
            let cell = Rect::new(
                grid.x + 8. + (idx % 3) as f32 * cw,
                grid.y + 8. + (idx / 3) as f32 * ch,
                cw,
                ch,
            );
            let key = id2(id("phone-icon"), idx as u64);
            let resp = self.ui.interact(key, cell);
            let press = self.ui.anim(
                key,
                if resp.down { 1. } else { 0. },
                motion::FAST,
                Ease::Soft,
            );
            let size = 72f32.min(ch - 36.).min(cw - 18.).max(18.) * (1. - 0.09 * press);
            let icon = Rect::new(
                cell.center().x - size * 0.5,
                cell.center().y - size * 0.5 - 13.,
                size,
                size,
            );
            crate::apps::draw_app_icon(&mut self.ui, kind, icon, false);
            self.ui.p.text_in(
                Rect::new(cell.x, icon.bottom() + 7., cw, 24.),
                &text::LABEL_MD,
                self.ui.locale.app(kind, lang),
                t.ink,
                0.5,
            );
            if resp.clicked {
                open = Some(kind);
            }
        }
        if r.bottom() - grid.bottom() > 68. {
            let help = Rect::new(24., grid.bottom() + 20., grid.w, 48.);
            self.ui
                .p
                .rect(help, 24., Paint::Solid(t.surface_base.with_alpha(0.9)));
            self.ui.p.text_in(
                help,
                &text::BODY_SM,
                lang.text(
                    "Сверху вниз — уведомления   ·   Снизу вверх — домой",
                    "Swipe down for notifications   ·   Swipe up for Home",
                ),
                t.ink_muted,
                0.5,
            );
        }
        if let Some(kind) = open {
            let current = self
                .windows
                .iter()
                .rev()
                .find(|w| !w.closing && w.app.kind() == kind)
                .map(|w| w.id);
            if let Some(wid) = current {
                self.set_minimized(wid, false);
            } else {
                self.open(kind, None);
            }
        }
    }

    fn phone_recents(&mut self, phone: &mut Phone, r: Rect) {
        let t = self.ui.theme;
        let lang = self.settings.language;
        let panel = r.inset(20.);
        self.ui.p.rect(panel, 26., Paint::Solid(t.surface_base));
        self.ui.p.text_in(
            Rect::new(panel.x + 24., panel.y + 12., panel.w - 48., 50.),
            &text::TITLE_LG,
            lang.text("Открытые приложения", "Open apps"),
            t.ink,
            0.,
        );
        let list = Rect::new(panel.x + 10., panel.y + 72., panel.w - 20., panel.h - 88.);
        let scroll = self.ui.scroll(
            id("phone-recents"),
            list,
            self.windows.len() as f32 * 86.,
            &mut phone.scroll,
        );
        self.ui.push_clip(list, 0.);
        let mut action = None;
        for (i, w) in self.windows.iter().rev().filter(|w| !w.closing).enumerate() {
            let row = Rect::new(list.x, list.y + 86. * i as f32 - scroll, list.w - 10., 80.);
            if row.intersect(&list).is_empty() {
                continue;
            }
            let (open, close) = row.split_left(row.w - 68.);
            let key = id2(id("phone-task"), w.id);
            self.ui.p.rect(row, 16., Paint::Solid(t.stroke_subtle));
            let kind = w.app.kind();
            crate::apps::draw_app_icon(
                &mut self.ui,
                kind,
                Rect::new(row.x + 14., row.y + 15., 50., 50.),
                false,
            );
            self.ui.p.text_in(
                Rect::new(row.x + 82., row.y, open.w - 90., 80.),
                &text::TITLE_MD,
                self.ui.locale.app(kind, lang),
                t.ink,
                0.,
            );
            self.ui
                .icon(Icon::IClose, close.center_box(20., 20.), t.ink_muted);
            if self.ui.interact(key, open).clicked {
                action = Some((w.id, false));
            }
            if self.ui.interact(id2(key, 1), close).clicked {
                action = Some((w.id, true));
            }
        }
        self.ui.pop_clip();
        if let Some((id, close)) = action {
            if close {
                self.close(id);
            } else {
                self.set_minimized(id, false);
            }
        }
        if self.windows.iter().all(|w| w.closing) {
            phone.recent = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{input::MouseButtons, system::DemoSystem};

    fn input(d: &mut Desktop, xy: (f32, f32), down: bool, dt: f64) {
        let time = d.ui.now + dt;
        d.frame(&FrameInput {
            width: 600,
            height: 1024,
            scale: 1.,
            time,
            mouse: Some(Vec2::new(xy.0, xy.1)),
            buttons: MouseButtons(if down { MouseButtons::LEFT } else { 0 }),
            ..Default::default()
        });
    }
    fn tap(d: &mut Desktop, x: f32, y: f32) {
        input(d, (x, y), false, 0.3);
        input(d, (x, y), true, 0.05);
        input(d, (x, y), false, 0.07);
    }

    #[test]
    fn portrait_home_keyboard_and_return_keep_terminal_state() {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.enable_phone();
        tap(&mut d, 480., 520.);
        let wid = d.focused.unwrap();
        assert_eq!(d.windows[0].app.kind(), AppKind::Terminal);
        tap(&mut d, 552., 997.);
        assert!(d.phone.as_ref().unwrap().keyboard);
        tap(&mut d, 32., 760.);
        let App::Terminal(terminal) = &d.windows[0].app else {
            panic!()
        };
        assert_eq!(terminal.input.text, "q");
        input(&mut d, (300., 990.), true, 0.1);
        input(&mut d, (300., 700.), false, 0.32);
        assert_eq!(d.focused, None);
        tap(&mut d, 480., 520.);
        assert_eq!(d.focused, Some(wid));
        assert_eq!(d.windows.len(), 1);
    }

    #[test]
    fn interior_scroll_does_not_trigger_edge_actions_and_long_press_shows_tasks() {
        let mut d = Desktop::new(DemoSystem::boxed());
        d.enable_phone();
        let wid = d.open(AppKind::Browser, None);
        input(&mut d, (200., 405.), true, 0.1);
        input(&mut d, (210., 120.), false, 0.32);
        assert_eq!(d.focused, Some(wid));
        input(&mut d, (300., 990.), true, 0.1);
        input(&mut d, (300., 990.), false, 0.70);
        assert!(d.phone.as_ref().unwrap().recent);
        tap(&mut d, 200., 177.);
        assert_eq!(d.focused, Some(wid));
        input(&mut d, (300., 21.), true, 0.1);
        input(&mut d, (300., 310.), false, 0.15);
        assert!(d.center_open);
    }

    #[test]
    fn launcher_uses_selected_visible_entry_on_enter() {
        let mut d = Desktop::new(DemoSystem::boxed());
        let mut input = FrameInput {
            width: 1024,
            height: 620,
            scale: 1.,
            time: 1.,
            ..Default::default()
        };
        d.frame(&input);
        d.toggle_launcher();
        input.time = 1.3;
        d.frame(&input);
        input.time = 1.6;
        for key in [Key::Right, Key::Right, Key::Enter] {
            input.keys.push(KeyEvent {
                key,
                down: true,
                mods: Default::default(),
            });
        }
        d.frame(&input);
        assert!(!d.launcher.open);
        assert_eq!(d.windows.last().unwrap().app.kind(), AppKind::Terminal);
    }
}
